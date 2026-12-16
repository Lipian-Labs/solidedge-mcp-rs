// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the SDK home is and which of its parts are there.

use std::fs;
use std::path::{Path, PathBuf};

use crate::help::classify_file_name;

/// File name of the compiled help file in the SDK home.
pub(crate) const HELP_FILE: &str = "sesdk.chm";
/// Folder name of the API samples in the SDK home.
pub(crate) const API_SAMPLES: &str = "API_Samples";
/// Folder name of the advanced material in the SDK home.
pub(crate) const ADVANCED: &str = "Advanced";
/// Folder name of the extracted sample-programs archive in the SDK home.
pub(crate) const SAMPLE_PROGRAMS: &str = "Sample_Programs";
/// Folder name of the SDK home below the install root, and of the archive's top-level folder.
pub(crate) const SDK_DIR: &str = "SDK";
/// Folder below `API_Samples` holding the `cs` and `vb` language folders.
const SAMPLES_DIR: &str = "Samples";
/// Folder name an SDK copy may keep already decompiled help pages in.
const EXTRACTED_HELP_DIR: &str = "chm_extract";

/// Namespace for finding and inspecting the SDK home; never constructed.
#[derive(Debug)]
pub enum SdkHome {}

/// Which candidate the SDK home came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdkSource {
    /// The path the caller passed explicitly (from `--sdk` or `SE_MCP_SDK`).
    Explicit,
    /// `<install root>\SDK`.
    InstallRoot,
    /// The per-user fallback folder.
    UserFallback,
}

/// The outcome of [`SdkHome::locate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdkLocation {
    /// A candidate exists.
    Found {
        /// The path to hand to [`SdkHome::inspect`] (as given; `inspect` resolves the accepted
        /// forms).
        home: PathBuf,
        /// Which candidate it was.
        source: SdkSource,
    },
    /// The explicit path does not exist. Nothing else is tried: the caller asked for this one.
    ExplicitMissing {
        /// The explicit path.
        path: PathBuf,
    },
    /// No candidate exists.
    NotFound {
        /// The candidates looked at, in lookup order.
        tried: Vec<PathBuf>,
    },
}

impl SdkLocation {
    /// The chosen path, when one was found.
    #[must_use]
    pub fn home(&self) -> Option<&Path> {
        match self {
            Self::Found { home, .. } => Some(home),
            Self::ExplicitMissing { .. } | Self::NotFound { .. } => None,
        }
    }
}

/// One part of the SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SdkPart {
    /// The compiled help file `sesdk.chm`.
    HelpFile,
    /// The `API_Samples` folder.
    ApiSamples,
    /// The `Advanced` folder.
    Advanced,
    /// The `Sample_Programs` folder (the separate sample-programs archive, extracted).
    SamplePrograms,
    /// A folder already holding decompiled help pages and a contents (`.hhc`) file.
    ExtractedHelp,
}

impl SdkPart {
    /// Every part, in report order.
    pub const ALL: [Self; 5] = [
        Self::HelpFile,
        Self::ApiSamples,
        Self::Advanced,
        Self::SamplePrograms,
        Self::ExtractedHelp,
    ];

    /// The file or folder name of the part in the SDK home (`chm_extract` for extracted help).
    #[must_use]
    pub fn file_name(self) -> &'static str {
        match self {
            Self::HelpFile => HELP_FILE,
            Self::ApiSamples => API_SAMPLES,
            Self::Advanced => ADVANCED,
            Self::SamplePrograms => SAMPLE_PROGRAMS,
            Self::ExtractedHelp => EXTRACTED_HELP_DIR,
        }
    }

    /// A short label for messages.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::HelpFile => "the SDK help file",
            Self::ApiSamples => "the API samples",
            Self::Advanced => "the advanced SDK material",
            Self::SamplePrograms => "the sample programs",
            Self::ExtractedHelp => "decompiled help pages",
        }
    }

    /// What the part adds, as a relative clause for messages.
    #[must_use]
    pub fn adds(self) -> &'static str {
        match self {
            Self::HelpFile => {
                "which adds the reference pages, programming guides and table of contents"
            }
            Self::ApiSamples => {
                "which add short C# and Visual Basic samples showing the API in use"
            }
            Self::Advanced => "which completes the SDK copy with its advanced material",
            Self::SamplePrograms => {
                "which add complete C#, Visual Basic and C++ sample projects from the separate \
                 sample-programs download"
            }
            Self::ExtractedHelp => "which replace the help file when it is missing",
        }
    }
}

/// One part and where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartStatus {
    /// The part.
    pub part: SdkPart,
    /// Its path, or `None` when it is missing.
    pub path: Option<PathBuf>,
}

/// The parts found in an SDK home, from [`SdkHome::inspect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkStatus {
    /// The resolved SDK home (for a path to the help file, its folder; for a folder holding an
    /// `SDK` folder, that folder).
    pub home: PathBuf,
    /// Every part in [`SdkPart::ALL`] order.
    pub parts: Vec<PartStatus>,
}

impl SdkStatus {
    /// Where `part` was found.
    #[must_use]
    pub fn path(&self, part: SdkPart) -> Option<&Path> {
        self.parts.iter().find(|p| p.part == part).and_then(|p| p.path.as_deref())
    }

    /// Whether `part` was found.
    #[must_use]
    pub fn has(&self, part: SdkPart) -> bool {
        self.path(part).is_some()
    }

    /// The parts a user can still add, in report order. Extracted help is never listed (it is
    /// made from the help file), and the help file is not listed when extracted help stands in.
    #[must_use]
    pub fn missing(&self) -> Vec<SdkPart> {
        self.parts
            .iter()
            .filter(|p| p.path.is_none())
            .map(|p| p.part)
            .filter(|part| match part {
                SdkPart::ExtractedHelp => false,
                SdkPart::HelpFile => !self.has(SdkPart::ExtractedHelp),
                _ => true,
            })
            .collect()
    }

    /// The lines to show the user: the home, each part found with its path, then one sentence
    /// per missing part saying what it adds and that it belongs under
    /// `<display_root>\SDK\<name>`. `display_root` is how the install root should be shown,
    /// e.g. the real path or a placeholder such as `<install root>`.
    #[must_use]
    pub fn lines(&self, display_root: &str) -> Vec<String> {
        let mut lines = vec![format!("SDK home: {}", self.home.display())];
        for part in &self.parts {
            if let Some(path) = &part.path {
                lines.push(format!("Found {}: {}", part.part.label(), path.display()));
            }
        }
        for part in self.missing() {
            lines.push(format!(
                "Missing {}, {}; it belongs at {display_root}\\{SDK_DIR}\\{}.",
                part.label(),
                part.adds(),
                part.file_name()
            ));
        }
        lines
    }
}

/// A sample folder to index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleRoot {
    /// Which layout it has.
    pub kind: SampleRootKind,
    /// The folder.
    pub path: PathBuf,
}

/// The layout of a sample folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleRootKind {
    /// `API_Samples\Samples`: language folders, then projects; read it with
    /// [`crate::help::read_samples`].
    ApiSamples,
    /// `Sample_Programs`: one folder per project; read it with
    /// [`crate::help::read_sample_programs`].
    SamplePrograms,
}

/// The sample folders of an inspected SDK home that exist, `API_Samples\Samples` first.
#[must_use]
pub fn sample_roots(status: &SdkStatus) -> Vec<SampleRoot> {
    let mut roots = Vec::new();
    if let Some(samples) =
        status.path(SdkPart::ApiSamples).and_then(|api| child(api, SAMPLES_DIR, Kind::Dir))
    {
        roots.push(SampleRoot { kind: SampleRootKind::ApiSamples, path: samples });
    }
    if let Some(programs) = status.path(SdkPart::SamplePrograms) {
        roots.push(SampleRoot {
            kind: SampleRootKind::SamplePrograms,
            path: programs.to_path_buf(),
        });
    }
    roots
}

impl SdkHome {
    /// Pick the SDK home: `explicit` when given (even when it does not exist, which is reported as
    /// [`SdkLocation::ExplicitMissing`]), else `<install_root>\SDK` when that folder exists, else
    /// `user_fallback` when it exists, else [`SdkLocation::NotFound`].
    ///
    /// Only existence is checked here; [`SdkHome::inspect`] says which parts are there.
    #[must_use]
    pub fn locate(
        explicit: Option<&Path>,
        install_root: Option<&Path>,
        user_fallback: Option<&Path>,
    ) -> SdkLocation {
        if let Some(path) = explicit {
            return if path.exists() {
                SdkLocation::Found { home: path.to_path_buf(), source: SdkSource::Explicit }
            } else {
                SdkLocation::ExplicitMissing { path: path.to_path_buf() }
            };
        }
        let mut tried = Vec::new();
        if let Some(root) = install_root {
            let home = child(root, SDK_DIR, Kind::Dir).unwrap_or_else(|| root.join(SDK_DIR));
            if home.is_dir() {
                return SdkLocation::Found { home, source: SdkSource::InstallRoot };
            }
            tried.push(home);
        }
        if let Some(fallback) = user_fallback {
            if fallback.is_dir() {
                return SdkLocation::Found {
                    home: fallback.to_path_buf(),
                    source: SdkSource::UserFallback,
                };
            }
            tried.push(fallback.to_path_buf());
        }
        SdkLocation::NotFound { tried }
    }

    /// Report which parts are at `path`. Accepted forms: the SDK home itself, a folder holding an
    /// `SDK` folder (when it holds no part itself), a path straight to the help file (its folder
    /// is the home), or a folder of already decompiled help pages. Names match case-insensitively.
    /// A path that does not exist comes back with every part missing.
    #[must_use]
    pub fn inspect(path: &Path) -> SdkStatus {
        let (home, help_file) = if path.is_file() {
            let is_chm = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("chm"));
            let parent = parent_or_dot(path);
            if is_chm { (parent, Some(path.to_path_buf())) } else { (path.to_path_buf(), None) }
        } else if path.is_dir() && !holds_any_part(path) {
            match child(path, SDK_DIR, Kind::Dir) {
                Some(sdk) => (sdk, None),
                None => (path.to_path_buf(), None),
            }
        } else {
            (path.to_path_buf(), None)
        };
        let found = |part: SdkPart| -> Option<PathBuf> {
            match part {
                SdkPart::HelpFile => {
                    help_file.clone().or_else(|| child(&home, HELP_FILE, Kind::File))
                }
                SdkPart::ApiSamples | SdkPart::Advanced | SdkPart::SamplePrograms => {
                    child(&home, part.file_name(), Kind::Dir)
                }
                SdkPart::ExtractedHelp => {
                    if is_extracted_help(&home) {
                        Some(home.clone())
                    } else {
                        child(&home, EXTRACTED_HELP_DIR, Kind::Dir)
                            .filter(|dir| is_extracted_help(dir))
                    }
                }
            }
        };
        let parts =
            SdkPart::ALL.iter().map(|&part| PartStatus { part, path: found(part) }).collect();
        SdkStatus { home, parts }
    }
}

/// The folder `path` is in; `.` for a bare file name, whose parent is empty.
fn parent_or_dot(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Whether `dir` directly holds one of the four placeable parts.
fn holds_any_part(dir: &Path) -> bool {
    child(dir, HELP_FILE, Kind::File).is_some()
        || [API_SAMPLES, ADVANCED, SAMPLE_PROGRAMS]
            .iter()
            .any(|name| child(dir, name, Kind::Dir).is_some())
}

/// Whether `dir` holds a contents (`.hhc`) file and at least one help page directly.
pub(crate) fn is_extracted_help(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let (mut contents, mut page) = (false, false);
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if has_extension(&name, "hhc") {
            contents = true;
        } else if classify_file_name(&name).is_some() {
            page = true;
        }
        if contents && page {
            return true;
        }
    }
    false
}

/// Whether `name` ends in `.ext`, ignoring ASCII case.
pub(crate) fn has_extension(name: &str, ext: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// What kind of child [`child`] looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A folder.
    Dir,
    /// A file.
    File,
}

/// The child of `dir` called `name` (ignoring ASCII case) of the given kind, links followed. The
/// path carries the name as it is on disk, so results match on every file system.
pub(crate) fn child(dir: &Path, name: &str, kind: Kind) -> Option<PathBuf> {
    let matches = |path: &Path| match kind {
        Kind::Dir => path.is_dir(),
        Kind::File => path.is_file(),
    };
    let Ok(entries) = fs::read_dir(dir) else {
        let exact = dir.join(name);
        return matches(&exact).then_some(exact);
    };
    let mut found: Vec<(bool, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let file_name = e.file_name();
            let file_name = file_name.to_string_lossy();
            file_name.eq_ignore_ascii_case(name).then(|| (file_name != name, e.path()))
        })
        .filter(|(_, p)| matches(p))
        .collect();
    // An exact-case match first, then by path.
    found.sort();
    found.into_iter().next().map(|(_, path)| path)
}

/// The entry of `dir` called `name` (ignoring ASCII case) of any kind, links not followed. When
/// `dir` cannot be listed, only the exact name is looked at.
pub(crate) fn child_any(dir: &Path, name: &str) -> Option<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        let exact = dir.join(name);
        return fs::symlink_metadata(&exact).is_ok().then_some(exact);
    };
    let mut found: Vec<(bool, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let file_name = e.file_name();
            let file_name = file_name.to_string_lossy();
            file_name.eq_ignore_ascii_case(name).then(|| (file_name != name, e.path()))
        })
        .collect();
    found.sort();
    found.into_iter().next().map(|(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_file_name_lives_in_the_current_folder() {
        assert_eq!(parent_or_dot(Path::new("sesdk.chm")), PathBuf::from("."));
        assert_eq!(parent_or_dot(Path::new("sdk/sesdk.chm")), PathBuf::from("sdk"));
    }
}
