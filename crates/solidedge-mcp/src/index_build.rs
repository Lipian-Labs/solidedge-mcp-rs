// SPDX-License-Identifier: MIT OR Apache-2.0
//! `index build`: read the signatures (type libraries, or IDL files), add what the optional SDK
//! holds (help pages and contents, API samples, sample programs), and write the index; plus the
//! human-readable reports of `index build` and `index stats`.
//!
//! The build is atomic: [`IndexBuilder`] writes a temporary file next to the target and renames it
//! over the target only when everything succeeded, so a failed build leaves an existing index as
//! it was.
//!
//! # The SDK
//!
//! The SDK home is found by the caller ([`crate::paths::locate_sdk`]) and inspected into a
//! [`SdkPlan`]. A compiled help file is decompiled into the help cache through the decompiler
//! passed to [`build_with`] ([`decompile_help`] by default; tests inject one). A failed decompile
//! never fails the build: the index is built without help pages (or from an extracted help folder
//! when the home also has one) and the report says why and what to do. Each part is optional and
//! independent.
//!
//! # Provenance
//!
//! The index records where it came from in its `meta` table: the source kind (`type libraries` or
//! `idl`), the tool version, the build time (UTC, RFC 3339), the full path of the signature source,
//! of the help folder, of the samples and sample-programs folders and of the SDK home, the SDK
//! parts used and missing, the help source kind (`compiled` or `extracted`), why the help file
//! could not be decompiled and why the table of contents was left out when those failed, and,
//! when no SDK was found, the missing parts and where the SDK belongs (`sdk_destination`). An
//! unreadable contents file never blocks the index. The index is local to the user and never
//! shared, so full paths are kept
//! there for `index stats`; the MCP tools never print metadata or paths.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use se_index::db::{
    BuildReport, DbError, IndexBuilder, IndexStats, MAX_SAMPLE_ID_BYTES, META_BUILT_AT,
    META_SOURCE_KIND, META_TOOL_VERSION, UnmatchReason,
};
use se_index::help::{
    HelpError, PageKind, PageOutcome, SampleLanguage, list_pages, read_page, read_sample_programs,
    read_samples, read_toc,
};
use se_index::idl::{Library, ParseOptions, parse_idl_file};
use se_index::sdk::{
    PartStatus, SampleRootKind, SdkError, SdkPart, SdkSource, SdkStatus, cached_decompile,
    contents_file, decompile_help, sample_roots,
};

use crate::paths::last_component;
use crate::sdk::{missing_lines, missing_lines_without_home, source_words};

/// Metadata key: the full path the signatures were read from (local to the user).
pub const META_SOURCE_PATH: &str = "source_path";
/// Metadata key: the full path of the help pages folder, when one was added.
pub const META_HELP_PATH: &str = "help_path";
/// Metadata key: the full path of the API samples folder, when one was added.
pub const META_SAMPLES_PATH: &str = "samples_path";
/// Metadata key: the full path of the sample-programs folder, when one was added.
pub const META_SAMPLE_PROGRAMS_PATH: &str = "sample_programs_path";
/// Metadata key: the full path of the SDK home, when one was found.
pub const META_SDK_HOME: &str = "sdk_home";
/// Metadata key: the SDK parts used, by file name, comma-separated.
pub const META_SDK_PARTS: &str = "sdk_parts";
/// Metadata key: the SDK parts missing, by file name, comma-separated.
pub const META_SDK_MISSING: &str = "sdk_missing";
/// Metadata key: `compiled` (the help file, decompiled) or `extracted` (a folder of pages).
pub const META_HELP_SOURCE: &str = "help_source";
/// Metadata key: why the compiled help file could not be decompiled, when that failed.
pub const META_HELP_FAILURE: &str = "help_failure";
/// Metadata key: why the table of contents was left out, when its file could not be read.
pub const META_CONTENTS_FAILURE: &str = "help_contents_failure";
/// Metadata key: where the SDK should go when none was found (`<install root>\SDK`, or a
/// placeholder for it), so `index stats` can repeat where each missing part belongs.
pub const META_SDK_DESTINATION: &str = "sdk_destination";
/// `source_kind` for type libraries.
pub const SOURCE_TYPE_LIBRARIES: &str = "type libraries";
/// `source_kind` for IDL files.
pub const SOURCE_IDL: &str = "idl";

/// The line printed when no help was added.
pub const NO_HELP_NOTE: &str = "No help was added: remarks, examples, guides and samples are \
    unavailable; signatures and one-line descriptions work. To add them, set the optional SDK up \
    with `solidedge-mcp sdk install <downloaded archive>...` (or point --sdk / SE_MCP_SDK at \
    it) and run `solidedge-mcp index build` again.";

/// The decompiler [`build_with`] uses: `(help file, cache root) -> decompiled folder`, with the
/// signature of [`decompile_help`].
pub type Decompiler<'a> = &'a dyn Fn(&Path, &Path) -> Result<PathBuf, SdkError>;

/// Where the signatures come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureSource {
    /// The type libraries of an installation's `Program` folder (Windows only).
    TypeLibraries {
        /// The `Program` folder.
        program: PathBuf,
    },
    /// The `*.idl` files directly in a folder (developer option, every platform).
    Idl {
        /// The folder.
        dir: PathBuf,
    },
}

/// Everything a build needs, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPlan {
    /// The index file to write.
    pub index: PathBuf,
    /// The signatures.
    pub signatures: SignatureSource,
    /// The optional SDK.
    pub sdk: SdkPlan,
}

/// The optional SDK, as found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkPlan {
    /// The home and its parts, or where it was looked for.
    pub found: FoundSdk,
    /// The folder decompiled help is cached in; `None` when it cannot be known.
    pub help_cache: Option<PathBuf>,
    /// The installation root, for saying where missing parts belong.
    pub install_root: Option<PathBuf>,
    /// How an explicit home was named (`--sdk` or `SE_MCP_SDK`), for the report.
    pub explicit_label: &'static str,
}

impl SdkPlan {
    /// No SDK, nothing looked at.
    #[must_use]
    pub fn none() -> Self {
        Self {
            found: FoundSdk::None { tried: Vec::new() },
            help_cache: None,
            install_root: None,
            explicit_label: "--sdk",
        }
    }

    /// The SDK at `path` (any form `SdkHome::inspect` accepts), named explicitly.
    #[must_use]
    pub fn at(path: &Path, help_cache: Option<PathBuf>) -> Self {
        Self {
            found: FoundSdk::Home {
                status: se_index::sdk::SdkHome::inspect_as(path, SdkSource::Explicit),
                source: SdkSource::Explicit,
            },
            help_cache,
            install_root: None,
            explicit_label: "--sdk",
        }
    }
}

/// What the SDK lookup found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoundSdk {
    /// A home, inspected.
    Home {
        /// Its parts.
        status: SdkStatus,
        /// Which candidate it was.
        source: SdkSource,
    },
    /// No home; the candidates looked at.
    None {
        /// In lookup order.
        tried: Vec<PathBuf>,
    },
}

/// A library that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRead {
    /// The file name it came from (last path component only).
    pub file: String,
    /// The library name.
    pub name: String,
    /// How many types it defines.
    pub types: usize,
}

/// A file that was left out, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The file name (last path component only).
    pub file: String,
    /// Why.
    pub reason: String,
}

/// What the help step read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HelpSummary {
    /// Help pages parsed and added.
    pub pages: usize,
    /// Help pages that could not be read or parsed.
    pub pages_skipped: Vec<Skipped>,
    /// Entries of the table of contents, when one was read.
    pub toc_entries: Option<usize>,
    /// Sample files added.
    pub samples: usize,
    /// Sample files or folders left out (build output, generated files, unreadable).
    pub samples_skipped: usize,
    /// Sample files left out because their id would be longer than [`MAX_SAMPLE_ID_BYTES`].
    pub samples_id_too_long: usize,
    /// Sample-program files added, by language label (`C#`, `C++`...).
    pub programs: BTreeMap<&'static str, usize>,
    /// Sample-program files or folders left out.
    pub programs_skipped: usize,
    /// Sample-program files left out because their id would be longer than
    /// [`MAX_SAMPLE_ID_BYTES`].
    pub programs_id_too_long: usize,
    /// Why the table of contents was left out, when its file could not be read.
    pub contents_failure: Option<String>,
}

impl HelpSummary {
    /// Sample-program files added, all languages.
    #[must_use]
    pub fn program_files(&self) -> usize {
        self.programs.values().fold(0, |a, n| a.saturating_add(*n))
    }
}

/// Where the help pages came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpSourceKind {
    /// The compiled help file, decompiled into the cache.
    Compiled,
    /// An already extracted help folder.
    Extracted,
}

impl HelpSourceKind {
    /// `compiled` or `extracted`, as stored.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compiled => "compiled",
            Self::Extracted => "extracted",
        }
    }
}

/// What the build did with the SDK.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SdkSummary {
    /// The SDK home, when one was found.
    pub home: Option<PathBuf>,
    /// How it was found, in words.
    pub found_as: Option<String>,
    /// The candidates looked at, when none was found.
    pub tried: Vec<PathBuf>,
    /// The parts indexed.
    pub used: Vec<SdkPart>,
    /// The parts found but not indexed.
    pub unused: Vec<SdkPart>,
    /// Where the help pages came from.
    pub help_source: Option<HelpSourceKind>,
    /// Why the compiled help file could not be decompiled, with what to do.
    pub help_failure: Option<String>,
    /// Where the SDK should go, when none was found.
    pub destination: Option<PathBuf>,
    /// The parts a user can still add.
    pub missing: Vec<SdkPart>,
    /// One line per missing part, saying where it belongs.
    pub missing_lines: Vec<String>,
}

/// What a build did.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildSummary {
    /// `type libraries` or `idl`.
    pub source_kind: &'static str,
    /// Libraries read, in order.
    pub libraries: Vec<LibraryRead>,
    /// Files left out.
    pub skipped: Vec<Skipped>,
    /// Constructs the IDL parser skipped, in all files.
    pub idl_diagnostics: usize,
    /// The help step, when any help, samples or sample programs were added.
    pub help: Option<HelpSummary>,
    /// The SDK lookup and what was used.
    pub sdk: SdkSummary,
    /// The builder's report.
    pub report: BuildReport,
    /// The index written.
    pub index: PathBuf,
    /// Its size in bytes.
    pub index_bytes: u64,
    /// The whole build, reading included.
    pub elapsed: Duration,
}

/// Why a build failed. An existing index is left untouched in every case.
#[derive(Debug)]
pub enum BuildError {
    /// Type libraries can only be read on Windows.
    TypeLibrariesNeedWindows,
    /// A folder could not be listed.
    ListFolder {
        /// The folder.
        path: PathBuf,
        /// What went wrong.
        reason: String,
    },
    /// The folder holds no signature files.
    NoSignatureFiles {
        /// The folder.
        path: PathBuf,
        /// What was looked for.
        what: &'static str,
    },
    /// Every signature file failed to read.
    NoLibraryRead {
        /// The files that failed, with the reasons.
        skipped: Vec<Skipped>,
    },
    /// The folder for the index could not be created.
    CreateDir {
        /// The folder.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// Help files could not be read.
    Help(HelpError),
    /// The index could not be written.
    Db(DbError),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TypeLibrariesNeedWindows => f.write_str(
                "reading type libraries needs Windows with Solid Edge installed; on other \
                 platforms build from IDL files with --idl <folder> (a developer option)",
            ),
            Self::ListFolder { path, reason } => {
                write!(f, "cannot list {}: {reason}", path.display())
            }
            Self::NoSignatureFiles { path, what } => {
                write!(f, "no {what} found in {}", path.display())
            }
            Self::NoLibraryRead { skipped } => {
                write!(f, "none of the {} signature files could be read", skipped.len())?;
                for s in skipped.iter().take(5) {
                    write!(f, "; {}: {}", s.file, s.reason)?;
                }
                Ok(())
            }
            Self::CreateDir { path, source } => {
                write!(f, "cannot create {}: {source}", path.display())
            }
            Self::Help(err) => write!(f, "reading the help failed: {err}"),
            Self::Db(err) => write!(f, "writing the index failed: {err}"),
        }
    }
}

impl std::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CreateDir { source, .. } => Some(source),
            Self::Help(err) => Some(err),
            Self::Db(err) => Some(err),
            _ => None,
        }
    }
}

impl From<DbError> for BuildError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

/// The libraries read and the files skipped.
struct Signatures {
    libraries: Vec<(String, Library)>,
    skipped: Vec<Skipped>,
    diagnostics: usize,
}

/// Run a build with the real help decompiler ([`decompile_help`]). `progress` receives one
/// line at a time (the caller sends it to stderr or drops it).
///
/// # Errors
///
/// [`BuildError`]; an existing index is left as it was.
pub fn build(plan: &BuildPlan, progress: &mut dyn FnMut(&str)) -> Result<BuildSummary, BuildError> {
    build_with(plan, progress, &decompile_help)
}

/// [`build`] with the help decompiler injected.
///
/// # Errors
///
/// [`BuildError`]; an existing index is left as it was. A failed decompile is not an error.
pub fn build_with(
    plan: &BuildPlan,
    progress: &mut dyn FnMut(&str),
    decompile: Decompiler<'_>,
) -> Result<BuildSummary, BuildError> {
    let started = Instant::now();
    let (source_kind, source_path, signatures) = match &plan.signatures {
        SignatureSource::Idl { dir } => (SOURCE_IDL, dir, read_idl_dir(dir, progress)?),
        SignatureSource::TypeLibraries { program } => {
            (SOURCE_TYPE_LIBRARIES, program, read_type_libraries(program, progress)?)
        }
    };
    let Signatures { libraries, mut skipped, diagnostics } = signatures;
    let libraries = dedupe(libraries, &mut skipped);
    if libraries.is_empty() {
        return Err(BuildError::NoLibraryRead { skipped });
    }

    let inputs = resolve_sdk(&plan.sdk, decompile, progress);

    if let Some(parent) = plan.index.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|source| BuildError::CreateDir { path: parent.to_path_buf(), source })?;
    }
    progress(&format!("writing the index to {}", plan.index.display()));
    let mut builder = IndexBuilder::create(&plan.index)?;
    let mut read = Vec::with_capacity(libraries.len());
    for (file, library) in &libraries {
        builder.add_library(library)?;
        read.push(LibraryRead {
            file: file.clone(),
            name: library.name.clone(),
            types: library.types.len(),
        });
    }
    builder.set_meta(META_SOURCE_KIND, source_kind)?;
    builder.set_meta(META_SOURCE_PATH, &source_path.display().to_string())?;
    builder.set_meta(META_TOOL_VERSION, env!("CARGO_PKG_VERSION"))?;
    builder.set_meta(META_BUILT_AT, &rfc3339_utc(SystemTime::now()))?;

    let mut help = add_help(
        &mut builder,
        inputs.pages.as_deref(),
        inputs.contents.as_deref(),
        inputs.api_samples.as_deref(),
        progress,
    )?;
    if let Some(dir) = &inputs.programs {
        let summary = help.get_or_insert_with(HelpSummary::default);
        add_sample_programs(&mut builder, dir, summary, progress)?;
    }
    record_sdk(&mut builder, &inputs.summary)?;

    progress("linking help to signatures and building the search index");
    let report = builder.finish()?;
    let index_bytes = fs::metadata(&plan.index).map_or(0, |m| m.len());
    Ok(BuildSummary {
        source_kind,
        libraries: read,
        skipped,
        idl_diagnostics: diagnostics,
        help,
        sdk: inputs.summary,
        report,
        index: plan.index.clone(),
        index_bytes,
        elapsed: started.elapsed(),
    })
}

/// The folders and files the SDK step feeds to the index, and what it did.
struct SdkInputs {
    pages: Option<PathBuf>,
    contents: Option<PathBuf>,
    api_samples: Option<PathBuf>,
    programs: Option<PathBuf>,
    summary: SdkSummary,
}

/// Work out what to index from the SDK: decompile the help file (or take extracted help), and
/// pick the sample folders. Never fails: a failed decompile is reported in the summary.
fn resolve_sdk(
    plan: &SdkPlan,
    decompile: Decompiler<'_>,
    progress: &mut dyn FnMut(&str),
) -> SdkInputs {
    let mut inputs = SdkInputs {
        pages: None,
        contents: None,
        api_samples: None,
        programs: None,
        summary: SdkSummary::default(),
    };
    let (status, source) = match &plan.found {
        FoundSdk::Home { status, source } => (status, *source),
        FoundSdk::None { tried } => {
            inputs.summary.tried.clone_from(tried);
            inputs.summary.destination = Some(
                plan.install_root
                    .as_deref()
                    .unwrap_or_else(|| Path::new(crate::sdk::INSTALL_PLACEHOLDER))
                    .join("SDK"),
            );
            inputs.summary.missing =
                SdkPart::ALL.into_iter().filter(|p| *p != SdkPart::ExtractedHelp).collect();
            inputs.summary.missing_lines = missing_lines_without_home(plan.install_root.as_deref());
            return inputs;
        }
    };
    let summary = &mut inputs.summary;
    summary.home = Some(status.home.clone());
    summary.found_as = Some(source_words(source, plan.explicit_label));
    summary.missing = status.missing();
    summary.missing_lines = missing_lines(status);
    progress(&format!("SDK home: {}", status.home.display()));

    if let Some(chm) = status.path(SdkPart::HelpFile) {
        match &plan.help_cache {
            Some(cache) => {
                let cached = cached_decompile(chm, cache).is_some();
                progress(if cached {
                    "using the decompiled help from the cache"
                } else {
                    "decompiling the SDK help file into the cache: the first run takes about a \
                     minute, later builds reuse it"
                });
                match decompile(chm, cache) {
                    Ok(dir) => {
                        inputs.contents = contents_file(&dir);
                        inputs.pages = Some(dir);
                        summary.help_source = Some(HelpSourceKind::Compiled);
                        summary.used.push(SdkPart::HelpFile);
                    }
                    Err(err) => {
                        progress(&format!("decompiling the help file failed: {err}"));
                        summary.help_failure = Some(decompile_failure(&err, cache));
                    }
                }
            }
            None => {
                summary.help_failure = Some(
                    "The compiled help file could not be decompiled: no folder is known for the \
                     decompiled help (the per-user data folder is unknown); set \
                     SE_MCP_HELP_CACHE to a writable folder and run `solidedge-mcp index build` \
                     again."
                        .to_owned(),
                );
            }
        }
    }
    if inputs.pages.is_none()
        && let Some(dir) = status.path(SdkPart::ExtractedHelp)
    {
        if summary.help_failure.is_some() {
            progress("using the extracted help folder instead");
        }
        inputs.contents = contents_file(dir);
        inputs.pages = Some(dir.to_path_buf());
        summary.help_source = Some(HelpSourceKind::Extracted);
        summary.used.push(SdkPart::ExtractedHelp);
    }
    for root in sample_roots(status) {
        match root.kind {
            SampleRootKind::ApiSamples => {
                inputs.api_samples = Some(root.path);
                summary.used.push(SdkPart::ApiSamples);
            }
            SampleRootKind::SamplePrograms => {
                inputs.programs = Some(root.path);
                summary.used.push(SdkPart::SamplePrograms);
            }
        }
    }
    summary.unused = status
        .parts
        .iter()
        .filter(|p| p.path.is_some() && !summary.used.contains(&p.part))
        .map(|p| p.part)
        .collect();
    inputs
}

/// Why decompiling failed, and what to do about it.
fn decompile_failure(err: &SdkError, cache: &Path) -> String {
    let advice = match err {
        SdkError::Unsupported { .. } => {
            "Decompiling the help file needs Windows; on this system point --sdk at an already \
             extracted help folder instead."
                .to_owned()
        }
        SdkError::SourceChanged { .. } => {
            "The help file changed while it was read; run `solidedge-mcp index build` again."
                .to_owned()
        }
        SdkError::HelpToolMissing { .. } => {
            "The Windows help tool hh.exe is missing; it is part of Windows (HTML Help), so \
             restore it and run `solidedge-mcp index build` again."
                .to_owned()
        }
        SdkError::Io { .. } | SdkError::CacheLock { .. } => format!(
            "Check that {} is writable (or set SE_MCP_HELP_CACHE to another folder) and run \
             `solidedge-mcp index build` again.",
            cache.display()
        ),
        SdkError::IncompleteDecompile { path_limit: true, names_too_long: true, .. } => {
            "Point --sdk (or SE_MCP_SDK) at a folder of help pages extracted with another tool \
             instead, or build without the help file."
                .to_owned()
        }
        SdkError::IncompleteDecompile { path_limit: true, .. } => format!(
            "The help cache folder {} has too long a path for hh.exe: set SE_MCP_HELP_CACHE to a \
             folder with a short path (for example C:\\se-help) and run `solidedge-mcp index \
             build` again.",
            cache.display()
        ),
        SdkError::IncompleteDecompile { .. } => {
            "Nothing was cached; run `solidedge-mcp index build` again, and if it keeps failing, \
             replace the help file with `solidedge-mcp sdk install --replace <SDK archive>`."
                .to_owned()
        }
        _ => "The help file may be damaged: replace it with `solidedge-mcp sdk install --replace \
              <SDK archive>` and run `solidedge-mcp index build` again."
            .to_owned(),
    };
    format!("The compiled help file could not be decompiled: {err}. {advice}")
}

/// Add the sample programs below `dir`.
fn add_sample_programs(
    builder: &mut IndexBuilder,
    dir: &Path,
    summary: &mut HelpSummary,
    progress: &mut dyn FnMut(&str),
) -> Result<(), BuildError> {
    progress("reading the sample programs");
    builder.set_meta(META_SAMPLE_PROGRAMS_PATH, &dir.display().to_string())?;
    let set = read_sample_programs(dir).map_err(BuildError::Help)?;
    for file in &set.files {
        if !builder.add_sample_program(file)? {
            summary.programs_id_too_long = summary.programs_id_too_long.saturating_add(1);
            continue;
        }
        let n = summary.programs.entry(SampleLanguage::from(file.language).label()).or_default();
        *n = n.saturating_add(1);
    }
    summary.programs_skipped = set.skipped.len();
    Ok(())
}

fn part_names(parts: impl Iterator<Item = SdkPart>) -> String {
    parts.map(SdkPart::file_name).collect::<Vec<_>>().join(", ")
}

/// Record what was used from the SDK in the index's metadata.
fn record_sdk(builder: &mut IndexBuilder, sdk: &SdkSummary) -> Result<(), BuildError> {
    let Some(home) = &sdk.home else {
        // No SDK: the missing parts and where they belong, apart from any found home.
        if let Some(destination) = &sdk.destination {
            builder.set_meta(META_SDK_DESTINATION, &destination.display().to_string())?;
            builder.set_meta(META_SDK_MISSING, &part_names(sdk.missing.iter().copied()))?;
        }
        return Ok(());
    };
    builder.set_meta(META_SDK_HOME, &home.display().to_string())?;
    builder.set_meta(META_SDK_PARTS, &part_names(sdk.used.iter().copied()))?;
    builder.set_meta(META_SDK_MISSING, &part_names(sdk.missing.iter().copied()))?;
    if let Some(kind) = sdk.help_source {
        builder.set_meta(META_HELP_SOURCE, kind.as_str())?;
    }
    if let Some(failure) = &sdk.help_failure {
        let cut: String = failure.chars().take(1000).collect();
        builder.set_meta(META_HELP_FAILURE, &cut)?;
    }
    Ok(())
}

/// Drop libraries that are the same library (name, uuid and version) as an earlier one, which
/// happens when a library is found both as a file and through its registration.
fn dedupe(libraries: Vec<(String, Library)>, skipped: &mut Vec<Skipped>) -> Vec<(String, Library)> {
    let mut seen: BTreeMap<(String, String, String), String> = BTreeMap::new();
    let mut out = Vec::with_capacity(libraries.len());
    for (file, library) in libraries {
        let key = (
            library.name.to_ascii_lowercase(),
            library.uuid.clone().unwrap_or_default().to_ascii_lowercase(),
            library.version.clone().unwrap_or_default(),
        );
        if let Some(first) = seen.get(&key) {
            skipped.push(Skipped { file, reason: format!("the same library as {first}") });
            continue;
        }
        seen.insert(key, file.clone());
        out.push((file, library));
    }
    out
}

fn read_idl_dir(dir: &Path, progress: &mut dyn FnMut(&str)) -> Result<Signatures, BuildError> {
    let entries = fs::read_dir(dir)
        .map_err(|e| BuildError::ListFolder { path: dir.to_path_buf(), reason: e.to_string() })?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("idl")))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(BuildError::NoSignatureFiles { path: dir.to_path_buf(), what: "*.idl files" });
    }
    let mut out = Signatures { libraries: Vec::new(), skipped: Vec::new(), diagnostics: 0 };
    for path in &files {
        let file = last_component(path);
        progress(&format!("reading {file}"));
        match parse_idl_file(path, &ParseOptions::default()) {
            Ok(parsed) => {
                out.diagnostics = out.diagnostics.saturating_add(parsed.diagnostics.len());
                for library in parsed.libraries {
                    out.libraries.push((file.clone(), library));
                }
            }
            Err(err) => out.skipped.push(Skipped { file, reason: err.to_string() }),
        }
    }
    Ok(out)
}

#[cfg(windows)]
fn read_type_libraries(
    program: &Path,
    progress: &mut dyn FnMut(&str),
) -> Result<Signatures, BuildError> {
    let files = se_com::typelib::discover_type_libraries(program, &[]).map_err(|e| {
        BuildError::ListFolder { path: program.to_path_buf(), reason: e.to_string() }
    })?;
    if files.is_empty() {
        return Err(BuildError::NoSignatureFiles {
            path: program.to_path_buf(),
            what: "type libraries",
        });
    }
    let total = files.len();
    let mut out = Signatures { libraries: Vec::new(), skipped: Vec::new(), diagnostics: 0 };
    for (n, path) in files.iter().enumerate() {
        let file = last_component(path);
        progress(&format!("reading {file} ({}/{total})", n.saturating_add(1)));
        match se_com::typelib::read_type_library(path) {
            Ok(library) => out.libraries.push((file, library)),
            Err(err) => out.skipped.push(Skipped { file, reason: err.to_string() }),
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
fn read_type_libraries(
    _program: &Path,
    _progress: &mut dyn FnMut(&str),
) -> Result<Signatures, BuildError> {
    Err(BuildError::TypeLibrariesNeedWindows)
}

/// How often the help step reports progress, in pages.
const PROGRESS_EVERY: usize = 2000;

/// THE HELP SEAM. Adds the optional help enrichment: the extracted help pages and contents file,
/// and the sample sources. Each part is optional; with none, nothing is added and `None` is
/// returned.
///
/// [`build_with`] passes the decompiled help (or an extracted help folder) and the API samples
/// of the SDK home; the sample programs are added next to it.
///
/// # Errors
///
/// [`BuildError::Help`] when the pages folder cannot be listed or the samples folder cannot be
/// read; a single page or sample that fails is counted and skipped instead.
pub fn add_help(
    builder: &mut IndexBuilder,
    pages: Option<&Path>,
    contents: Option<&Path>,
    samples: Option<&Path>,
    progress: &mut dyn FnMut(&str),
) -> Result<Option<HelpSummary>, BuildError> {
    if pages.is_none() && contents.is_none() && samples.is_none() {
        return Ok(None);
    }
    let mut summary = HelpSummary::default();
    if let Some(dir) = pages {
        let builder_meta = dir.display().to_string();
        builder.set_meta(META_HELP_PATH, &builder_meta)?;
        let files = list_pages(dir).map_err(BuildError::Help)?;
        let total = files.len();
        progress(&format!("reading {total} help pages"));
        for (n, path) in files.iter().enumerate() {
            if n > 0 && n % PROGRESS_EVERY == 0 {
                progress(&format!("  {n}/{total} help pages"));
            }
            match read_page(path) {
                Ok(PageOutcome::Parsed(page)) => {
                    builder.add_help_page(&page)?;
                    summary.pages = summary.pages.saturating_add(1);
                }
                Ok(PageOutcome::Skipped { file_name, reason }) => {
                    summary
                        .pages_skipped
                        .push(Skipped { file: file_name, reason: format!("{reason:?}") });
                }
                Err(err) => summary
                    .pages_skipped
                    .push(Skipped { file: last_component(path), reason: err.to_string() }),
            }
        }
    }
    if let Some(file) = contents {
        progress("reading the table of contents");
        // Optional help never blocks the index: an unreadable contents file is left out.
        match read_toc(file) {
            Ok(toc) => {
                builder.set_toc(&toc)?;
                summary.toc_entries = Some(toc.entries.len());
            }
            Err(err) => {
                let why = format!(
                    "The table of contents was left out: {err}. Pages and samples were indexed."
                );
                progress(&why);
                let cut: String = why.chars().take(1000).collect();
                builder.set_meta(META_CONTENTS_FAILURE, &cut)?;
                summary.contents_failure = Some(why);
            }
        }
    }
    if let Some(dir) = samples {
        progress("reading the samples");
        builder.set_meta(META_SAMPLES_PATH, &dir.display().to_string())?;
        let set = read_samples(dir).map_err(BuildError::Help)?;
        for sample in &set.files {
            if builder.add_sample(sample)? {
                summary.samples = summary.samples.saturating_add(1);
            } else {
                summary.samples_id_too_long = summary.samples_id_too_long.saturating_add(1);
            }
        }
        summary.samples_skipped = set.skipped.len();
    }
    Ok(Some(summary))
}

/// `time` as `YYYY-MM-DDTHH:MM:SSZ` (UTC). Times before 1970 or past year 9999 read as the epoch.
#[must_use]
pub fn rfc3339_utc(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    civil(secs).unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's `civil_from_days`).
fn civil(secs: u64) -> Option<String> {
    let days = secs.checked_div(86_400)?;
    let rem = secs.checked_rem(86_400)?;
    let (hour, minute, second) =
        (rem.checked_div(3600)?, rem.checked_rem(3600)?.checked_div(60)?, rem.checked_rem(60)?);
    let z = days.checked_add(719_468)?;
    let era = z.checked_div(146_097)?;
    let doe = z.checked_sub(era.checked_mul(146_097)?)?;
    let yoe = doe
        .checked_sub(doe.checked_div(1460)?)?
        .checked_add(doe.checked_div(36_524)?)?
        .checked_sub(doe.checked_div(146_096)?)?
        .checked_div(365)?;
    let doy = doe.checked_sub(
        yoe.checked_mul(365)?
            .checked_add(yoe.checked_div(4)?)?
            .checked_sub(yoe.checked_div(100)?)?,
    )?;
    let mp = doy.checked_mul(5)?.checked_add(2)?.checked_div(153)?;
    let day =
        doy.checked_sub(mp.checked_mul(153)?.checked_add(2)?.checked_div(5)?)?.checked_add(1)?;
    let month = if mp < 10 { mp.checked_add(3)? } else { mp.checked_sub(9)? };
    let year = yoe.checked_add(era.checked_mul(400)?)?.checked_add(u64::from(month <= 2))?;
    if year > 9999 {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"))
}

/// A byte count for people: `812 KiB`, `14.2 MiB`.
#[must_use]
pub fn human_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes < KIB {
        format!("{bytes} bytes")
    } else if bytes < MIB {
        format!("{} KiB", bytes.checked_div(KIB).unwrap_or(0))
    } else {
        let tenths = bytes.saturating_mul(10).checked_div(MIB).unwrap_or(0);
        format!(
            "{}.{} MiB",
            tenths.checked_div(10).unwrap_or(0),
            tenths.checked_rem(10).unwrap_or(0)
        )
    }
}

fn kind_name(kind: PageKind) -> &'static str {
    match kind {
        PageKind::Library => "library pages",
        PageKind::Type => "type pages",
        PageKind::Members => "member-list pages",
        PageKind::Member => "member pages",
        PageKind::Topic => "topic pages",
    }
}

/// The report `index build` prints on stdout.
#[must_use]
pub fn report_lines(summary: &BuildSummary) -> Vec<String> {
    let r = &summary.report;
    let mut lines = vec![format!("Index built from {}.", summary.source_kind)];
    lines.push(format!("Libraries read: {}", summary.libraries.len()));
    for lib in &summary.libraries {
        lines.push(format!("  {} ({}): {} types", lib.name, lib.file, lib.types));
    }
    if !summary.skipped.is_empty() {
        lines.push(format!("Skipped: {}", summary.skipped.len()));
        for s in &summary.skipped {
            lines.push(format!("  {}: {}", s.file, s.reason));
        }
    }
    if summary.idl_diagnostics > 0 {
        lines.push(format!("IDL constructs skipped by the parser: {}", summary.idl_diagnostics));
    }
    lines.push(format!(
        "Types: {}  Members: {}  Parameters: {}  Enum values: {}  Constants: {}",
        r.rows_in("types"),
        r.rows_in("members"),
        r.rows_in("params"),
        r.rows_in("enum_values"),
        r.rows_in("constants"),
    ));
    lines.extend(sdk_lines(&summary.sdk));
    match &summary.help {
        None => lines.push(NO_HELP_NOTE.to_owned()),
        Some(help) => {
            lines.push(format!(
                "Help pages read: {} (skipped {})",
                help.pages,
                help.pages_skipped.len()
            ));
            for (kind, m) in &r.pages {
                lines.push(format!(
                    "  {}: {} matched, {} unmatched",
                    kind_name(*kind),
                    m.matched,
                    m.unmatched
                ));
            }
            let mut reasons: BTreeMap<UnmatchReason, u64> = BTreeMap::new();
            for u in &r.unmatched {
                let n = reasons.entry(u.reason).or_default();
                *n = n.saturating_add(1);
            }
            if !reasons.is_empty() {
                let text: Vec<String> =
                    reasons.iter().map(|(reason, n)| format!("{} {n}", reason.as_str())).collect();
                lines.push(format!(
                    "  unmatched pages stay searchable as help-only ({})",
                    text.join(", ")
                ));
            }
            lines.push(format!("Guide topics: {}", r.rows_in("topics")));
            match help.toc_entries {
                Some(n) => lines.push(format!("Table of contents entries: {n}")),
                None => match &help.contents_failure {
                    Some(why) => lines.push(why.clone()),
                    None => lines.push("Table of contents: none found (no .hhc file)".to_owned()),
                },
            }
            lines.push(format!(
                "Samples: {} files (left out {}{})",
                help.samples,
                help.samples_skipped,
                id_too_long_words(help.samples_id_too_long)
            ));
            let by_language: Vec<String> =
                help.programs.iter().map(|(language, n)| format!("{language} {n}")).collect();
            if summary.sdk.used.contains(&SdkPart::SamplePrograms) {
                lines.push(format!(
                    "Sample programs: {} files{} (left out {}{})",
                    help.program_files(),
                    if by_language.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", by_language.join(", "))
                    },
                    help.programs_skipped,
                    id_too_long_words(help.programs_id_too_long)
                ));
            }
        }
    }
    lines.push(format!("Index: {} ({})", summary.index.display(), human_size(summary.index_bytes)));
    lines.push(format!("Time: {}", ascii_duration(summary.elapsed)));
    lines
}

/// `; N more whose id would be over 256 bytes` when `n` is not zero, else nothing.
fn id_too_long_words(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        format!("; {n} more whose id would be over {MAX_SAMPLE_ID_BYTES} bytes")
    }
}

/// A duration as `<n> ms` below a second, else `<n.n> s`: ASCII only, unlike `Duration`'s
/// `Debug` (which writes `µs`), because Windows consoles are often not UTF-8.
#[must_use]
pub fn ascii_duration(elapsed: Duration) -> String {
    if elapsed < Duration::from_secs(1) {
        format!("{} ms", elapsed.as_millis())
    } else {
        format!("{:.1} s", elapsed.as_secs_f64())
    }
}

fn part_words(part: SdkPart, sdk: &SdkSummary) -> String {
    match (part, sdk.help_source) {
        (SdkPart::HelpFile, Some(HelpSourceKind::Compiled)) => {
            format!("{} (decompiled into the help cache)", part.file_name())
        }
        (SdkPart::ExtractedHelp, _) => format!("{} (extracted help pages)", part.file_name()),
        _ => part.file_name().to_owned(),
    }
}

/// The SDK part of the `index build` report.
fn sdk_lines(sdk: &SdkSummary) -> Vec<String> {
    let mut lines = Vec::new();
    match &sdk.home {
        Some(home) => {
            lines.push(format!(
                "SDK home: {} ({})",
                home.display(),
                sdk.found_as.as_deref().unwrap_or("found")
            ));
            if sdk.used.is_empty() {
                lines.push("SDK parts used: none".to_owned());
            } else {
                let used: Vec<String> = sdk.used.iter().map(|p| part_words(*p, sdk)).collect();
                lines.push(format!("SDK parts used: {}", used.join(", ")));
            }
            if !sdk.unused.is_empty() {
                lines.push(format!(
                    "SDK parts found but not indexed: {}",
                    part_names(sdk.unused.iter().copied())
                ));
            }
        }
        None => {
            let tried: Vec<String> = sdk.tried.iter().map(|p| p.display().to_string()).collect();
            lines.push(if tried.is_empty() {
                "No SDK found (none named).".to_owned()
            } else {
                format!("No SDK found (looked in: {}).", tried.join(", "))
            });
        }
    }
    if let Some(failure) = &sdk.help_failure {
        lines.push(failure.clone());
        lines.push(if sdk.help_source == Some(HelpSourceKind::Extracted) {
            "The extracted help pages in the SDK home were used instead.".to_owned()
        } else {
            "Help pages were not added.".to_owned()
        });
    }
    lines.extend(sdk.missing_lines.iter().cloned());
    lines
}

/// The missing-part lines of an index's SDK, rebuilt from its metadata.
fn stored_missing_lines(meta: &[(String, String)]) -> Vec<String> {
    let get = |key: &str| meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let Some(home) = get(META_SDK_HOME).or_else(|| get(META_SDK_DESTINATION)) else {
        return Vec::new();
    };
    let home = PathBuf::from(home);
    let missing: Vec<&str> =
        get(META_SDK_MISSING).unwrap_or("").split(", ").filter(|n| !n.is_empty()).collect();
    let help_missing = missing.contains(&SdkPart::HelpFile.file_name());
    let parts = SdkPart::ALL
        .into_iter()
        .map(|part| {
            let absent = match part {
                SdkPart::ExtractedHelp => help_missing,
                _ => missing.contains(&part.file_name()),
            };
            PartStatus { part, path: (!absent).then(|| home.join(part.file_name())) }
        })
        .collect();
    missing_lines(&SdkStatus { home, parts })
}

/// The report `index stats` prints on stdout.
#[must_use]
pub fn stats_lines(path: &Path, size: u64, stats: &IndexStats) -> Vec<String> {
    let mut lines = vec![
        format!("Index: {} ({})", path.display(), human_size(size)),
        format!("Schema version: {}", stats.schema_version),
    ];
    for (key, value) in &stats.meta {
        if key != "schema_version" {
            lines.push(format!("{key}: {value}"));
        }
    }
    lines.push("Rows:".to_owned());
    for (table, n) in &stats.rows {
        lines.push(format!("  {table:<20} {n}"));
    }
    if stats.has_help {
        lines.push(format!(
            "Help pages: {} matched to signatures, {} help-only",
            stats.matched_help_pages, stats.unmatched_help_pages
        ));
        if !stats.missing.is_empty() {
            lines.push(format!("Missing: {}", stats.missing.join(", ")));
        }
    } else {
        lines.push(NO_HELP_NOTE.to_owned());
    }
    lines.extend(stored_missing_lines(&stats.meta));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_ascii() {
        assert_eq!(ascii_duration(Duration::from_micros(250)), "0 ms");
        assert_eq!(ascii_duration(Duration::from_millis(26)), "26 ms");
        assert_eq!(ascii_duration(Duration::from_millis(62_340)), "62.3 s");
    }

    #[test]
    fn rfc3339_dates() {
        let at = |secs| rfc3339_utc(UNIX_EPOCH + Duration::from_secs(secs));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        // 2000-02-29: a leap day in a century leap year.
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(951_868_800), "2000-03-01T00:00:00Z");
        // One second before 2025-01-01.
        assert_eq!(at(1_735_689_599), "2024-12-31T23:59:59Z");
        assert_eq!(at(1_735_689_600 + 3_723), "2025-01-01T01:02:03Z");
        // Out of range: no date rather than a panic.
        assert_eq!(civil(u64::MAX), None);
        assert_eq!(civil(253_402_300_800), None);
        assert_eq!(civil(253_402_300_799).as_deref(), Some("9999-12-31T23:59:59Z"));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(0), "0 bytes");
        assert_eq!(human_size(1023), "1023 bytes");
        assert_eq!(human_size(2048), "2 KiB");
        assert_eq!(human_size(1024 * 1024), "1.0 MiB");
        assert_eq!(human_size(15 * 1024 * 1024 / 10 + 1), "1.5 MiB");
    }

    #[test]
    fn duplicates_are_skipped() {
        let lib = |name: &str, uuid: &str| Library {
            name: name.to_owned(),
            uuid: Some(uuid.to_owned()),
            version: Some("1.0".to_owned()),
            ..Library::default()
        };
        let mut skipped = Vec::new();
        let kept = dedupe(
            vec![
                ("a.tlb".to_owned(), lib("FixtureLib", "AAAA")),
                ("b.dll".to_owned(), lib("fixturelib", "aaaa")),
                ("c.tlb".to_owned(), lib("FixtureLib", "BBBB")),
            ],
            &mut skipped,
        );
        let files: Vec<&str> = kept.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(files, ["a.tlb", "c.tlb"]);
        assert_eq!(
            skipped,
            [Skipped { file: "b.dll".to_owned(), reason: "the same library as a.tlb".to_owned() }]
        );
    }
}
