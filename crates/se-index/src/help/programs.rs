// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading the separately downloaded sample programs: one folder per project directly below the
//! root, sources in C#, Visual Basic (.NET and classic) and C++ anywhere inside, next to plenty of
//! binaries and build output.

use std::collections::BTreeMap;
use std::path::Path;

use super::samples::{relative, sorted_entries};
use super::text::decode_text;
use super::{
    HelpError, MAX_SAMPLE_BYTES, MAX_SAMPLE_DEPTH, SampleSkipReason, SkippedSample, read_capped,
};

/// The language of a sample-program source file, from its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProgramLanguage {
    /// A `.cs` file.
    CSharp,
    /// A `.vb` file (Visual Basic .NET).
    VisualBasic,
    /// A `.cpp` or `.h` file.
    Cpp,
    /// A `.bas`, `.frm` or `.cls` file (classic Visual Basic).
    VisualBasic6,
}

impl ProgramLanguage {
    fn from_name(name: &str) -> Option<Self> {
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "cs" => Some(Self::CSharp),
            "vb" => Some(Self::VisualBasic),
            "cpp" | "h" => Some(Self::Cpp),
            "bas" | "frm" | "cls" => Some(Self::VisualBasic6),
            _ => None,
        }
    }
}

/// One sample-program source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramFile {
    /// The language, from the file extension.
    pub language: ProgramLanguage,
    /// The project: the top-level folder the file is in.
    pub project: String,
    /// The path relative to the project folder, with `/` separators.
    pub relative_path: String,
    /// The source text, decoded from UTF-8, UTF-16 (with a byte-order mark) or Windows-1252.
    pub source: String,
}

/// Everything read from a sample-programs folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProgramSet {
    /// The source files, sorted by project, then path.
    pub files: Vec<ProgramFile>,
    /// What was left out, with paths relative to the root. Files that are not sources are
    /// ignored silently.
    pub skipped: Vec<SkippedSample>,
}

impl ProgramSet {
    /// How many files or folders were skipped, per [`SampleSkipReason::label`].
    #[must_use]
    pub fn skipped_by_reason(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for skipped in &self.skipped {
            let count: &mut usize = counts.entry(skipped.reason.label()).or_default();
            *count = count.saturating_add(1);
        }
        counts
    }
}

/// Folders never walked into: build output and IDE state (matched case-insensitively).
const SKIPPED_FOLDERS: [&str; 6] = ["bin", "obj", ".vs", "debug", "release", "interops"];

/// Generated files: designer, resource and assembly-info files.
fn is_generated(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains(".designer.")
        || lower.starts_with("assemblyinfo.")
        || lower == "resource.h"
        || lower.ends_with(".g.cs")
        || lower.ends_with(".g.vb")
        || lower.ends_with(".g.i.cs")
}

/// Read the sample programs below `dir`: each folder directly inside it is one project.
///
/// `.cs`, `.vb`, `.cpp`, `.h`, `.bas`, `.frm` and `.cls` files are read; build-output and IDE
/// folders (`bin`, `obj`, `.vs`, `Debug`, `Release`, `interops`), generated files (designer,
/// `AssemblyInfo`, `resource.h`, `*.g.*`), files over [`MAX_SAMPLE_BYTES`], files that are not
/// text, special files (pipes, devices), sources directly in `dir`, and anything unreadable are
/// skipped and listed in
/// [`ProgramSet::skipped`]. Links are not followed; folders deeper than [`MAX_SAMPLE_DEPTH`] are
/// skipped.
///
/// # Errors
///
/// [`HelpError::Io`] when `dir` itself cannot be listed.
pub fn read_sample_programs(dir: &Path) -> Result<ProgramSet, HelpError> {
    let mut set = ProgramSet::default();
    for (name, path, file_type) in sorted_entries(dir)? {
        if file_type.is_symlink() {
            skip(&mut set, dir, &path, SampleSkipReason::Link);
        } else if file_type.is_dir() {
            if is_skipped_folder(&name) {
                skip(&mut set, dir, &path, SampleSkipReason::BuildOutput);
            } else {
                walk(dir, &path, (&name, &path), 0, &mut set);
            }
        } else if ProgramLanguage::from_name(&name).is_some() {
            skip(&mut set, dir, &path, SampleSkipReason::OutsideProject);
        }
    }
    set.files.sort_by(|a, b| {
        (a.project.as_str(), a.relative_path.as_str())
            .cmp(&(b.project.as_str(), b.relative_path.as_str()))
    });
    Ok(set)
}

fn is_skipped_folder(name: &str) -> bool {
    SKIPPED_FOLDERS.iter().any(|f| name.eq_ignore_ascii_case(f))
}

fn skip(set: &mut ProgramSet, root: &Path, path: &Path, reason: SampleSkipReason) {
    set.skipped.push(SkippedSample { path: relative(root, path), reason });
}

/// Walk `dir` inside the project `project` (its name and folder).
fn walk(root: &Path, dir: &Path, project: (&str, &Path), depth: usize, set: &mut ProgramSet) {
    if depth > MAX_SAMPLE_DEPTH {
        skip(set, root, dir, SampleSkipReason::TooDeep);
        return;
    }
    let entries = match sorted_entries(dir) {
        Ok(entries) => entries,
        Err(err) => {
            skip(set, root, dir, SampleSkipReason::Unreadable(err.to_string()));
            return;
        }
    };
    for (name, path, file_type) in entries {
        if file_type.is_symlink() {
            skip(set, root, &path, SampleSkipReason::Link);
        } else if file_type.is_dir() {
            if is_skipped_folder(&name) {
                skip(set, root, &path, SampleSkipReason::BuildOutput);
            } else {
                walk(root, &path, project, depth.saturating_add(1), set);
            }
        } else if let Some(language) = ProgramLanguage::from_name(&name) {
            if !file_type.is_file() {
                // A pipe or device named like a source: opening it could block for ever.
                skip(set, root, &path, SampleSkipReason::NotAFile);
                continue;
            }
            if is_generated(&name) {
                skip(set, root, &path, SampleSkipReason::Generated);
                continue;
            }
            match read_capped(&path, MAX_SAMPLE_BYTES) {
                Ok(bytes) => match decode_text(&bytes) {
                    Some(source) => set.files.push(ProgramFile {
                        language,
                        project: project.0.to_owned(),
                        relative_path: relative(project.1, &path),
                        source,
                    }),
                    None => skip(set, root, &path, SampleSkipReason::NotText),
                },
                Err(HelpError::TooLarge { size, limit, .. }) => {
                    skip(set, root, &path, SampleSkipReason::TooLarge { size, limit });
                }
                Err(err) => skip(set, root, &path, SampleSkipReason::Unreadable(err.to_string())),
            }
        }
    }
}
