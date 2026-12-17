// SPDX-License-Identifier: MIT OR Apache-2.0
//! The optional SDK as the command line and the tools show it: where its home is, which parts
//! are there, what to do next, and setting it up from the downloads the user points at.
//!
//! The finding, inspecting and installing is `se_index::sdk`; this module only words the result,
//! once for `sdk status` / `sdk install` (full paths) and once for the MCP tools, which show no
//! path but the SDK home and the part names.

use std::path::{Path, PathBuf};

use se_index::sdk::{
    HomeChoice, HomeReason, InstallOptions, InstallReport, SdkHome, SdkLocation, SdkPart,
    SdkSource, SdkStatus, SourceKind, choose_home, choose_home_with, install_sources,
};

use crate::paths::{INSTALL_ENV, Origin};

/// How the installation root is shown when it is not known.
pub const INSTALL_PLACEHOLDER: &str = "<Solid Edge install>";

/// What a lookup found: the location and, when there is a home, what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkView {
    /// Where the lookup ended.
    pub location: SdkLocation,
    /// The parts in the home, when one was found.
    pub status: Option<SdkStatus>,
    /// The installation root, when known.
    pub install_root: Option<PathBuf>,
    /// Where the installation root came from (`--install`, `SE_MCP_INSTALL`, or the registry),
    /// so the suggested `index build` selects the same SDK home.
    pub install_origin: Origin,
    /// A per-user SDK that also holds parts but is ignored because the installation's won.
    pub ignored: Option<PathBuf>,
}

impl SdkView {
    /// Inspect the home `location` found, if any; `install_origin` says where `install_root`
    /// came from; `user_home` is the per-user SDK folder the lookup was given, to tell when it
    /// holds parts but lost to the installation's.
    #[must_use]
    pub fn new(
        location: SdkLocation,
        install_root: Option<PathBuf>,
        install_origin: Origin,
        user_home: Option<&Path>,
    ) -> Self {
        let status = match &location {
            SdkLocation::Found { home, source } => Some(SdkHome::inspect_as(home, *source)),
            SdkLocation::ExplicitMissing { .. } | SdkLocation::NotFound { .. } => None,
        };
        let ignored = SdkHome::ignored_fallback(&location, user_home);
        Self { location, status, install_root, install_origin, ignored }
    }

    /// The settings that selected this view's home, for the suggested `index build`;
    /// `explicit_label` is how an explicit home was named (`--sdk` or `SE_MCP_SDK`).
    #[must_use]
    pub fn selection<'a>(&'a self, explicit_label: &'a str) -> Selection<'a> {
        match &self.location {
            SdkLocation::Found { home, source: SdkSource::Explicit } => {
                Selection::Named { path: home, label: explicit_label }
            }
            _ => Selection::Lookup {
                root: self.install_root.as_deref(),
                origin: self.install_origin,
            },
        }
    }
}

/// The settings that select an SDK home, which the suggested `index build` must repeat so it
/// finds the same home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection<'a> {
    /// The home was named by `--sdk` or `SE_MCP_SDK` (`label`), as `path`.
    Named {
        /// The SDK path as named.
        path: &'a Path,
        /// `--sdk` or `SE_MCP_SDK`.
        label: &'a str,
    },
    /// The default lookup found (or would find) the home from the installation root `root`,
    /// named by `--install` ([`Origin::Flag`]), `SE_MCP_INSTALL` ([`Origin::Env`]), or known
    /// from the registry or not at all ([`Origin::Default`]).
    Lookup {
        /// The installation root, when known.
        root: Option<&'a Path>,
        /// Where it came from.
        origin: Origin,
    },
}

/// A suggested command that must select the same SDK home as the report it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suggested {
    /// `solidedge-mcp index build`.
    Build,
    /// `solidedge-mcp sdk install <archive or folder>...`.
    Install,
}

impl Suggested {
    fn base(self) -> &'static str {
        match self {
            Self::Build => "solidedge-mcp index build",
            Self::Install => "solidedge-mcp sdk install <archive or folder>...",
        }
    }
}

/// `path` in double quotes for a Windows command line, so a path with spaces stays one argument.
/// Backslashes right before the closing quote are doubled: the Windows argument rules read `\"`
/// as a literal quote and `\\"` as one backslash and the end of the quotes. Other backslashes
/// stay as they are.
#[must_use]
pub fn quoted(path: &Path) -> String {
    let text = path.display().to_string();
    let trailing = text.len().saturating_sub(text.trim_end_matches('\\').len());
    format!("\"{text}{}\"", "\\".repeat(trailing))
}

/// The `kind` command that selects the same SDK home as `selection`, in backticks with every
/// path [`quoted`]: `--sdk "<path>"` after `--sdk`; after `SE_MCP_SDK`, the bare command only
/// while the variable stays set, or the flag form; `--install "<root>"` when the default lookup
/// started from `--install`; after `SE_MCP_INSTALL`, the bare command only while it stays set,
/// or (with `show_root`) the flag form; else the bare command. `sdk install` needs a folder, so
/// a help file named as the home is given as its folder there. Shared by `sdk install`,
/// `sdk status` and the MCP tools.
#[must_use]
pub fn suggested(kind: Suggested, selection: Selection<'_>, show_root: bool) -> String {
    let base = kind.base();
    let flagged = |flag: &str, path: &Path| format!("`{base} {flag} {}`", quoted(path));
    match selection {
        Selection::Named { path, .. } if kind == Suggested::Install && path.is_file() => {
            flagged("--sdk", path.parent().unwrap_or(path))
        }
        Selection::Named { path, label: "--sdk" } => flagged("--sdk", path),
        Selection::Named { path, label } => {
            format!("`{base}` with {label} still set (or {})", flagged("--sdk", path))
        }
        Selection::Lookup { root: Some(root), origin: Origin::Flag } => flagged("--install", root),
        Selection::Lookup { root: Some(root), origin: Origin::Env } if show_root => {
            format!("`{base}` with {INSTALL_ENV} still set (or {})", flagged("--install", root))
        }
        Selection::Lookup { root: Some(_), origin: Origin::Env } => {
            format!("`{base}` with {INSTALL_ENV} still set")
        }
        Selection::Lookup { .. } => format!("`{base}`"),
    }
}

/// The `index build` command that selects the same SDK home as `selection` ([`suggested`]).
#[must_use]
pub fn build_command(selection: Selection<'_>) -> String {
    suggested(Suggested::Build, selection, true)
}

/// Where a home came from, in words.
#[must_use]
pub fn source_words(source: SdkSource, explicit_label: &str) -> String {
    match source {
        SdkSource::Explicit => format!("named by {explicit_label}"),
        SdkSource::InstallRoot => "the installation's SDK folder".to_owned(),
        SdkSource::UserFallback => "the per-user SDK folder".to_owned(),
    }
}

/// The line `SdkStatus::lines` gives for each missing part, pointing at the home in use. When
/// the home is not called `SDK` (an explicit folder), the same sentence names the home itself,
/// so the advice never splits the SDK over two folders.
#[must_use]
pub fn missing_lines(status: &SdkStatus) -> Vec<String> {
    let found = status.parts.iter().filter(|p| p.path.is_some()).count();
    let named_sdk = status.home.file_name().is_some_and(|n| n.eq_ignore_ascii_case("SDK"));
    match status.home.parent().filter(|p| named_sdk && !p.as_os_str().is_empty()) {
        Some(root) => status
            .lines(&root.display().to_string())
            .into_iter()
            .skip(found.saturating_add(1))
            .collect(),
        None => status
            .missing()
            .into_iter()
            .map(|part| {
                format!(
                    "Missing {}, {}; it belongs at {}.",
                    part.label(),
                    part.adds(),
                    status.home.join(part.file_name()).display()
                )
            })
            .collect(),
    }
}

/// The missing-part lines when there is no SDK home at all: every part, under
/// `<install root>\SDK` (or a placeholder when the installation is unknown).
#[must_use]
pub fn missing_lines_without_home(install_root: Option<&Path>) -> Vec<String> {
    let root = install_root.map_or_else(|| PathBuf::from(INSTALL_PLACEHOLDER), Path::to_path_buf);
    let status = SdkHome::inspect(&root.join("SDK"));
    let display =
        install_root.map_or_else(|| INSTALL_PLACEHOLDER.to_owned(), |r| r.display().to_string());
    status.lines(&display).into_iter().skip(1).collect()
}

/// The parts the index uses (the help file or extracted help, the API samples, the sample
/// programs) that are present.
#[must_use]
pub fn is_complete(status: &SdkStatus) -> bool {
    status.missing().is_empty()
}

/// Who reads the report: the command line (full paths, commands) or an MCP tool (the SDK home
/// and part names only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// `solidedge-mcp sdk status`.
    Cli,
    /// `se_sdk_status`.
    Tool,
}

/// The report of `sdk status` and `se_sdk_status`: the home (or the places tried), each part
/// found or missing, and the next step.
#[must_use]
pub fn status_lines(view: &SdkView, explicit_label: &str, audience: Audience) -> Vec<String> {
    let mut lines = Vec::new();
    let selection = view.selection(explicit_label);
    // The tool shows no host path but the home's: an installation root that did not supply the
    // home (the per-user fallback was used) stays out of its suggestions.
    let show_root = audience == Audience::Cli
        || !matches!(view.location, SdkLocation::Found { source: SdkSource::UserFallback, .. });
    let build = suggested(Suggested::Build, selection, show_root);
    let install = suggested(Suggested::Install, selection, show_root);
    let install_cmd = match audience {
        Audience::Cli => install,
        Audience::Tool => {
            format!("the se_sdk_install tool (needs SE_MCP_MODE=engineer or full) or {install}")
        }
    };
    match (&view.location, &view.status) {
        (SdkLocation::Found { source, .. }, Some(status)) => {
            lines.push(format!(
                "SDK home: {} ({})",
                status.home.display(),
                source_words(*source, explicit_label)
            ));
            for part in &status.parts {
                if let Some(path) = &part.path {
                    lines.push(match audience {
                        Audience::Cli => {
                            format!("Found {}: {}", part.part.label(), path.display())
                        }
                        Audience::Tool => {
                            format!("Found {} ({})", part.part.label(), part.part.file_name())
                        }
                    });
                }
            }
            lines.extend(missing_lines(status));
            if let Some(ignored) = &view.ignored {
                lines.push(format!(
                    "A per-user SDK at {} also holds parts; it is ignored because the \
                     installation's SDK folder comes first. Move its parts into the installation's \
                     SDK folder, or remove it.",
                    ignored.display()
                ));
            }
            let has_help = status.has(SdkPart::HelpFile) || status.has(SdkPart::ExtractedHelp);
            if is_complete(status) {
                lines.push(format!(
                    "Next step: run {build} to index it{}.",
                    if status.has(SdkPart::HelpFile) {
                        " (the first build decompiles the help file, about a minute)"
                    } else {
                        ""
                    }
                ));
            } else if has_help
                || status.has(SdkPart::ApiSamples)
                || status.has(SdkPart::SamplePrograms)
            {
                lines.push(format!(
                    "Next step: add the missing parts with {install_cmd} (the SDK download or the \
                     sample-programs download), then run {build}. What is there is already \
                     indexed by the same command."
                ));
            } else {
                lines.push(format!(
                    "Next step: set the SDK up with {install_cmd}, then run {build}."
                ));
            }
        }
        (location, _) => {
            lines.push("No SDK home found. The SDK is optional: without it every lookup works from the type libraries, without remarks, examples, guides and samples.".to_owned());
            if let SdkLocation::NotFound { tried } = location
                && !tried.is_empty()
            {
                let tried: Vec<String> = tried.iter().map(|p| p.display().to_string()).collect();
                lines.push(format!("Looked in: {}", tried.join(", ")));
            }
            lines.extend(missing_lines_without_home(view.install_root.as_deref()));
            lines.push(format!(
                "Next step: download the Solid Edge SDK and the sample programs from Siemens (a \
                 login is needed; this tool never downloads them), then run {install_cmd}, naming \
                 the downloaded archives, or extract them into the layout above by hand. Then \
                 run {build}."
            ));
        }
    }
    lines
}

/// Where `sdk install` puts the SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallTarget {
    /// A home the user named (`--sdk` or `SE_MCP_SDK`).
    Explicit {
        /// The home.
        home: PathBuf,
        /// `--sdk` or `SE_MCP_SDK`.
        label: &'static str,
    },
    /// The home [`choose_home`] picked.
    Chosen {
        /// The home and why.
        choice: HomeChoice,
        /// The installation root it was picked from, when known.
        install_root: Option<PathBuf>,
        /// Where the installation root came from (`--install`, `SE_MCP_INSTALL`, the registry).
        install_origin: Origin,
    },
}

impl InstallTarget {
    /// The home to install into.
    #[must_use]
    pub fn home(&self) -> &Path {
        match self {
            Self::Explicit { home, .. } => home,
            Self::Chosen { choice, .. } => &choice.path,
        }
    }

    /// The settings that selected the home, for the suggested `index build`: a home the default
    /// lookup would not find ([`shadowed`]) is named by `--sdk`.
    #[must_use]
    pub fn selection(&self) -> Selection<'_> {
        match self {
            Self::Explicit { home, label } => Selection::Named { path: home, label },
            Self::Chosen { choice, .. } if shadowed(self) => {
                Selection::Named { path: &choice.path, label: "--sdk" }
            }
            Self::Chosen { install_root, install_origin, .. } => {
                Selection::Lookup { root: install_root.as_deref(), origin: *install_origin }
            }
        }
    }
}

/// The home for a named path: an existing file's folder, a folder holding an `SDK` folder (and
/// no part itself) that `SDK` folder, else the path as given (created when missing).
#[must_use]
pub fn explicit_home(path: &Path) -> PathBuf {
    SdkHome::inspect(path).home
}

/// The install target a named path (`--sdk` or `SE_MCP_SDK`, called `label`) gives. Installing
/// needs a folder: a path naming a file (such as the help file, which `index build` and
/// `sdk status` accept) is refused, because the install would go into the file's folder and
/// could replace a help file there that later builds do not use.
///
/// # Errors
///
/// A message for the user when `path` is a file.
pub fn explicit_target(path: &Path, label: &'static str) -> Result<InstallTarget, String> {
    if path.is_file() {
        return Err(format!(
            "{label} names the file {}, but installing needs the SDK folder: name the folder the \
             SDK goes into{}",
            path.display(),
            if label == "--sdk" {
                String::new()
            } else {
                format!(", or unset {label} to use the installation's SDK folder")
            }
        ));
    }
    Ok(InstallTarget::Explicit { home: explicit_home(path), label })
}

/// Pick the home: `<install root>\SDK` when writable, else `user_fallback`. `writable` replaces
/// the real writability probe (for tests). The per-user folder is needed only when the
/// installation's cannot be used, so an unknown one (`None`) is an error only then.
///
/// # Errors
///
/// A message for the user when the installation's SDK folder cannot be used and no per-user
/// folder is known.
pub fn choose(
    install_root: Option<&Path>,
    user_fallback: Option<&Path>,
    writable: Option<&dyn Fn(&Path) -> bool>,
) -> Result<HomeChoice, String> {
    let fallback = user_fallback.unwrap_or_else(|| Path::new(""));
    let choice = match writable {
        Some(writable) => choose_home_with(install_root, fallback, writable),
        None => choose_home(install_root, fallback),
    };
    let in_install =
        matches!(choice.reason, HomeReason::InstallSdkWritable | HomeReason::InstallRootWritable);
    if !in_install && user_fallback.is_none() {
        let why = match &choice.reason {
            HomeReason::InstallNotWritable { tested } => {
                format!("{} is not writable", tested.display())
            }
            HomeReason::InstallSdkOccupied { path } => {
                format!("{} exists but is not a folder", path.display())
            }
            _ => "no Solid Edge installation was found".to_owned(),
        };
        return Err(format!(
            "The SDK cannot go into the installation ({why}), and the per-user folder is unknown \
             because LOCALAPPDATA is not set. Name a folder with --sdk (or SE_MCP_SDK), or run \
             with LOCALAPPDATA set."
        ));
    }
    Ok(choice)
}

fn kind_words(kind: &SourceKind) -> String {
    match kind {
        SourceKind::SdkArchive => "the SDK archive".to_owned(),
        SourceKind::SampleProgramsArchive => "the sample-programs archive".to_owned(),
        SourceKind::SdkFolder => "an extracted SDK folder".to_owned(),
        SourceKind::SampleProgramsFolder => "an extracted sample-programs folder".to_owned(),
        SourceKind::HelpFile => "the SDK help file".to_owned(),
        SourceKind::Unknown { .. } => "not recognised".to_owned(),
    }
}

/// Why the home was picked, in words; the elevation advice when the per-user folder was used
/// because the installation folder is not writable.
#[must_use]
pub fn target_lines(target: &InstallTarget) -> Vec<String> {
    let home = target.home().display();
    match target {
        InstallTarget::Explicit { label, .. } => {
            vec![format!("SDK home: {home} (named by {label})")]
        }
        InstallTarget::Chosen { choice, .. } => match &choice.reason {
            HomeReason::InstallSdkWritable => {
                vec![format!("SDK home: {home} (the installation's SDK folder)")]
            }
            HomeReason::InstallRootWritable => {
                vec![format!("SDK home: {home} (the installation's SDK folder, created now)")]
            }
            HomeReason::InstallNotWritable { tested } if shadowed(target) => vec![
                format!("SDK home: {home} (the per-user SDK folder)"),
                format!(
                    "The per-user SDK folder is used because {} is not writable (an installation \
                     under Program Files needs administrator rights). That folder already holds \
                     part of the SDK, and `index build` looks there first, so it does not find \
                     these parts by itself: run `solidedge-mcp index build --sdk \"{home}\"` \
                     (or set SE_MCP_SDK to it). To use the conventional <Solid Edge install>\\SDK \
                     instead, run `solidedge-mcp sdk install` from an elevated (administrator) \
                     prompt.",
                    tested.display()
                ),
            ],
            HomeReason::InstallNotWritable { tested } => vec![
                format!("SDK home: {home} (the per-user SDK folder)"),
                format!(
                    "The per-user SDK folder is used because {} is not writable (an installation \
                     under Program Files needs administrator rights). `index build` finds the SDK \
                     there too. To use the conventional <Solid Edge install>\\SDK instead, run \
                     `solidedge-mcp sdk install` from an elevated (administrator) prompt.",
                    tested.display()
                ),
            ],
            HomeReason::InstallSdkOccupied { path } => vec![
                format!("SDK home: {home} (the per-user SDK folder)"),
                format!(
                    "The per-user SDK folder is used because {} exists but is not a folder.",
                    path.display()
                ),
            ],
            HomeReason::NoInstallRoot => vec![
                format!("SDK home: {home} (the per-user SDK folder)"),
                "The per-user SDK folder is used because no Solid Edge installation was found \
                 (pass --install <folder> or set SE_MCP_INSTALL to use its SDK folder)."
                    .to_owned(),
            ],
        },
    }
}

/// Whether the install went to the per-user folder while the (unwritable) installation SDK folder
/// holds a part: lookup prefers that folder, so `index build` must be pointed at the home.
#[must_use]
pub fn shadowed(target: &InstallTarget) -> bool {
    matches!(
        target,
        InstallTarget::Chosen {
            choice: HomeChoice { reason: HomeReason::InstallNotWritable { tested }, .. },
            ..
        } if SdkHome::holds_a_part(tested)
    )
}

/// The `index build` command that finds the target's home, as the next step names it:
/// [`build_command`] for the settings that selected it ([`InstallTarget::selection`]).
#[must_use]
pub fn next_build(target: &InstallTarget) -> String {
    build_command(target.selection())
}

/// The outcome of [`install`]: the report lines and whether every source was set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    /// What to show.
    pub lines: Vec<String>,
    /// Every source was set up without an error (parts skipped as present are fine).
    pub ok: bool,
}

/// Install `sources` into the target's home and word the result. `replace_hint` is how the user
/// asks for replacing (`--replace`, or `replace: true` for the tool).
#[must_use]
pub fn install(
    sources: &[PathBuf],
    target: &InstallTarget,
    replace: bool,
    replace_hint: &str,
) -> InstallOutcome {
    let report = install_sources(sources, target.home(), InstallOptions { replace });
    let mut lines = target_lines(target);
    lines.extend(report_lines(&report, replace_hint, &next_build(target)));
    InstallOutcome { lines, ok: report.is_ok() }
}

/// One block per source: what it was, what was placed, skipped or left out (top-level entries
/// that are not SDK parts, never written into the home), or why it was refused.
#[must_use]
pub fn report_lines(report: &InstallReport, replace_hint: &str, build: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(err) = &report.home_error {
        lines.push(format!("The SDK home could not be used: {err}. Nothing was installed."));
    }
    let mut placed = 0usize;
    for source in &report.sources {
        lines.push(format!("{}: {}", source.source.display(), kind_words(&source.kind)));
        for part in &source.placed {
            placed = placed.saturating_add(1);
            let verb = if part.replaced { "replaced" } else { "placed" };
            lines.push(format!("  {verb} {}", part.name));
        }
        for part in &source.skipped {
            lines.push(format!(
                "  skipped {}: already in the SDK home (use {replace_hint} to replace it)",
                part.name
            ));
        }
        if !source.ignored.is_empty() {
            lines.push(format!("  Left out (not SDK parts): {}", source.ignored.join(", ")));
        }
        if let Some(err) = &source.error {
            lines.push(format!("  failed: {err}"));
        }
    }
    let failed = report.sources.iter().filter(|s| s.error.is_some()).count();
    if failed > 0 {
        lines.push(format!(
            "{failed} of {} sources failed. Parts already placed remain, including those from \
             the other sources; fix the failed sources and run the install again to retry them \
             (parts already there are skipped).",
            report.sources.len()
        ));
    }
    if placed > 0 {
        lines.push(format!(
            "Next step: run {build} to index the SDK (the first build decompiles the help \
             file, about a minute)."
        ));
    } else if failed == 0 && report.home_error.is_none() {
        lines.push("Nothing new was placed; the SDK home already had every part.".to_owned());
    }
    lines
}
