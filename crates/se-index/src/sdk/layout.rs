// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the SDK home is and which of its parts are there.

use std::fs;
use std::path::{Path, PathBuf};

use crate::help::{PageName, classify_file_name};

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
    /// A folder already holding decompiled help pages (a contents `.hhc` file is optional).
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
    /// [`SdkLocation::ExplicitMissing`]), else `<install_root>\SDK` when it holds at least one
    /// recognised part, else `user_fallback` when it holds at least one, else
    /// [`SdkLocation::NotFound`] with the candidates looked at.
    ///
    /// An existing but empty candidate is passed over: Solid Edge creates `<install root>\SDK`
    /// holding only a readme, and when `install_sources` could not write there the SDK went to
    /// the per-user folder instead. When both candidates hold parts, the installation's wins (see
    /// [`SdkHome::ignored_fallback`]).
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
        if let Some(home) = install_root.map(install_sdk) {
            if holds_a_part(&home) {
                return SdkLocation::Found { home, source: SdkSource::InstallRoot };
            }
            tried.push(home);
        }
        if let Some(fallback) = user_fallback {
            if holds_a_part(fallback) {
                return SdkLocation::Found {
                    home: fallback.to_path_buf(),
                    source: SdkSource::UserFallback,
                };
            }
            tried.push(fallback.to_path_buf());
        }
        SdkLocation::NotFound { tried }
    }

    /// The per-user folder [`SdkHome::locate`] passed over because the installation's SDK folder
    /// won: `Some(user_fallback)` when `location` came from the installation and `user_fallback`
    /// also holds at least one recognised part.
    #[must_use]
    pub fn ignored_fallback(
        location: &SdkLocation,
        user_fallback: Option<&Path>,
    ) -> Option<PathBuf> {
        match location {
            SdkLocation::Found { source: SdkSource::InstallRoot, .. } => {
                user_fallback.filter(|f| holds_a_part(f)).map(Path::to_path_buf)
            }
            _ => None,
        }
    }

    /// Whether `path` is a folder [`SdkHome::locate`] would take as an SDK home: it holds at
    /// least one recognised part (by the strict rule, so a lone readme page does not count).
    #[must_use]
    pub fn holds_a_part(path: &Path) -> bool {
        holds_a_part(path)
    }

    /// Report which parts are at `path`. Accepted forms: the SDK home itself, a folder holding an
    /// `SDK` folder (when it holds no part itself), a path straight to the help file (its folder
    /// is the home), or a folder of already decompiled help pages. Names match case-insensitively.
    /// A path that does not exist comes back with every part missing.
    ///
    /// Extracted help is looked for in this order: the home's `chm_extract` folder (help pages
    /// are enough there); the home itself when it holds a contents (`.hhc`) file or at least one
    /// reference page (a library, type, member-list or member page by its name); and, only when
    /// nothing else was found at all, the home itself when it holds any help page, so a folder of
    /// pages named on purpose works without a contents file. A lone readme-like page next to other
    /// parts is never taken for the help. [`SdkHome::locate`] does not use that last, lenient rule:
    /// a folder holding only such a page is not an SDK home. For a folder the user named
    /// explicitly, see [`SdkHome::inspect_as`].
    #[must_use]
    pub fn inspect(path: &Path) -> SdkStatus {
        Self::inspect_with(path, PagesRule::WhenAlone)
    }

    /// [`SdkHome::inspect`] for a home found as `source`. A folder named explicitly
    /// ([`SdkSource::Explicit`]) takes help pages alone as extracted help whatever else it holds
    /// (such as `API_Samples` next to topic pages): the user pointed at it on purpose. A help file
    /// named explicitly does not extend that to its folder, whose other pages were not pointed
    /// at; it keeps the rules of [`SdkHome::inspect`], as do homes the default lookup found, so a
    /// readme page next to the help file or in the installation's SDK folder is never taken for
    /// the help.
    #[must_use]
    pub fn inspect_as(path: &Path, source: SdkSource) -> SdkStatus {
        let rule = match source {
            SdkSource::Explicit if !path.is_file() => PagesRule::Always,
            SdkSource::Explicit | SdkSource::InstallRoot | SdkSource::UserFallback => {
                PagesRule::WhenAlone
            }
        };
        Self::inspect_with(path, rule)
    }

    fn inspect_with(path: &Path, rule: PagesRule) -> SdkStatus {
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
                SdkPart::ExtractedHelp => child(&home, EXTRACTED_HELP_DIR, Kind::Dir)
                    .filter(|dir| is_extracted_help(dir))
                    .or_else(|| is_reference_help(&home).then(|| home.clone())),
            }
        };
        let mut parts: Vec<PartStatus> =
            SdkPart::ALL.iter().map(|&part| PartStatus { part, path: found(part) }).collect();
        let pages_count = match rule {
            PagesRule::Strict => false,
            PagesRule::WhenAlone => parts.iter().all(|p| p.path.is_none()),
            PagesRule::Always => true,
        };
        if pages_count && is_extracted_help(&home) {
            for p in &mut parts {
                if p.part == SdkPart::ExtractedHelp && p.path.is_none() {
                    p.path = Some(home.clone());
                }
            }
        }
        SdkStatus { home, parts }
    }
}

/// When help pages alone (no contents file, no reference page) make the home extracted help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PagesRule {
    /// Never: the default lookup deciding whether a folder is an SDK home at all.
    Strict,
    /// Only when no other part was found ([`SdkHome::inspect`]).
    WhenAlone,
    /// Whatever else the home holds: a home named explicitly ([`SdkHome::inspect_as`]).
    Always,
}

/// `<root>\SDK`, with the name as it is on disk when it exists.
fn install_sdk(root: &Path) -> PathBuf {
    child(root, SDK_DIR, Kind::Dir).unwrap_or_else(|| root.join(SDK_DIR))
}

/// Whether `path` is a folder in which [`SdkHome::inspect`] finds at least one part.
fn holds_a_part(path: &Path) -> bool {
    path.is_dir()
        && SdkHome::inspect_with(path, PagesRule::Strict).parts.iter().any(|p| p.path.is_some())
}

/// The folder `path` is in; `.` for a bare file name, whose parent is empty.
fn parent_or_dot(path: &Path) -> PathBuf {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// The parts an install places directly in the SDK home, by name and kind: the only top-level
/// entries `install_sources` ever moves into a home or replaces there. `chm_extract` (extracted
/// help) counts only when it holds help pages ([`qualifies_as_part`]), the rule
/// [`SdkHome::inspect`] applies to it.
pub(crate) const PLACEABLE_PARTS: [(&str, Kind); 5] = [
    (HELP_FILE, Kind::File),
    (API_SAMPLES, Kind::Dir),
    (ADVANCED, Kind::Dir),
    (SAMPLE_PROGRAMS, Kind::Dir),
    (EXTRACTED_HELP_DIR, Kind::Dir),
];

/// Whether a top-level entry called `name` of kind `kind` is one of the [`PLACEABLE_PARTS`],
/// ignoring ASCII case.
pub(crate) fn is_placeable_part(name: &str, kind: Kind) -> bool {
    PLACEABLE_PARTS.iter().any(|(part, k)| *k == kind && part.eq_ignore_ascii_case(name))
}

/// Whether the entry at `path`, called `name`, of kind `kind`, is a placeable part: one of the
/// [`PLACEABLE_PARTS`] by name and kind and, for `chm_extract`, a folder holding help pages.
pub(crate) fn qualifies_as_part(path: &Path, name: &str, kind: Kind) -> bool {
    is_placeable_part(name, kind)
        && (!name.eq_ignore_ascii_case(EXTRACTED_HELP_DIR) || is_extracted_help(path))
}

/// Whether `dir` directly holds one of the placeable parts.
fn holds_any_part(dir: &Path) -> bool {
    PLACEABLE_PARTS.iter().any(|(name, kind)| {
        child(dir, name, *kind).is_some_and(|path| qualifies_as_part(&path, name, *kind))
    })
}

/// Whether `dir` directly holds help pages and either a contents (`.hhc`) file or at least one
/// reference page (a library, type, member-list or member page): stronger evidence of extracted
/// help than any page, since an SDK folder may hold a readme page.
fn is_reference_help(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    is_extracted_help(dir)
        && entries.flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            entry.file_type().is_ok_and(|t| t.is_file())
                && (has_extension(&name, "hhc")
                    || classify_file_name(&name)
                        .is_some_and(|p| !matches!(p, PageName::Topic { .. })))
        })
}

/// Whether `dir` directly holds at least one help page; a contents (`.hhc`) file is optional, as
/// [`crate::help`] treats it (without one the index has no table of contents). Freshly decompiled
/// output is checked more strictly, in the decompiler.
pub(crate) fn is_extracted_help(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_type().is_ok_and(|t| t.is_file())
            && classify_file_name(&entry.file_name().to_string_lossy()).is_some()
    })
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
