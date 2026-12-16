// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where things are: the index file, the Solid Edge installation, the optional extracted help
//! folder and the samples next to it.
//!
//! Everything here is pure apart from file-system existence checks: the environment is passed in
//! through [`Env`], so precedence rules are unit-tested with an injected environment.
//!
//! - Index: `--index <path>` > `SE_MCP_INDEX` > the per-user default ([`default_index_path`]).
//! - Installation: `--install <path>` > `SE_MCP_INSTALL` > the registry (Windows only, through
//!   `se_com::typelib::find_install_dir`). An installation root or its `Program` folder is
//!   accepted.
//! - Help: `--sdk <path>` > `SE_MCP_SDK` > none. The folder is an already extracted help folder
//!   (`.html` pages and an `.hhc` contents file) or a folder whose `chm_extract` child is one;
//!   samples are taken from `API_Samples/Samples` in that folder or next to the help folder.
//!
//! An environment variable set to an empty string counts as unset.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Names the index file, overriding the per-user default.
pub const INDEX_ENV: &str = "SE_MCP_INDEX";
/// Names the Solid Edge installation (its root or its `Program` folder).
pub const INSTALL_ENV: &str = "SE_MCP_INSTALL";
/// Names the optional SDK copy or extracted help folder.
pub const SDK_ENV: &str = "SE_MCP_SDK";
/// The folder under the per-user data folder that holds the index.
pub const DATA_DIR_NAME: &str = "solidedge-mcp-rs";
/// The index file name.
pub const INDEX_FILE_NAME: &str = "index.db";
/// The child folder of an SDK copy that holds the extracted help.
pub const HELP_CHILD: &str = "chm_extract";

/// Reads environment variables. [`ProcessEnv`] reads the real ones; tests pass a map.
pub trait Env {
    /// The value of `key`, `None` when unset.
    fn var(&self, key: &str) -> Option<OsString>;
}

/// The process environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, key: &str) -> Option<OsString> {
        std::env::var_os(key)
    }
}

/// A fixed set of variables, for tests and for callers that build an environment by hand.
#[derive(Debug, Clone, Copy)]
pub struct FixedEnv<'a>(pub &'a [(&'a str, &'a str)]);

impl Env for FixedEnv<'_> {
    fn var(&self, key: &str) -> Option<OsString> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| OsString::from(v))
    }
}

/// A variable's value, `None` when unset or empty.
fn non_empty(env: &dyn Env, key: &str) -> Option<OsString> {
    env.var(key).filter(|v| !v.is_empty())
}

/// Where a path came from, for reports and messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A command-line option.
    Flag,
    /// An environment variable.
    Env,
    /// The built-in default (index) or the registry (installation).
    Default,
}

/// A path that could not be worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// No per-user data folder is known: the variables that name it are unset.
    NoDataDir {
        /// The variables that were looked at.
        tried: &'static str,
    },
    /// The installation folder given does not exist or is not a folder.
    InstallNotFound {
        /// The path as given.
        path: PathBuf,
    },
    /// No installation was named and the registry does not know one.
    NoInstall,
    /// The help folder given does not exist or is not a folder.
    SdkNotFound {
        /// The path as given.
        path: PathBuf,
    },
    /// The folder exists but holds neither extracted help nor samples.
    NotExtractedHelp {
        /// The path as given.
        path: PathBuf,
        /// It holds a compiled help file (`.chm`) that is not extracted yet.
        has_compiled_help: bool,
    },
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDataDir { tried } => write!(
                f,
                "cannot tell where to keep the index: {tried} not set; pass --index <path> or set \
                 {INDEX_ENV}"
            ),
            Self::InstallNotFound { path } => {
                write!(f, "the Solid Edge installation folder {} does not exist", path.display())
            }
            Self::NoInstall => write!(
                f,
                "no Solid Edge installation found: pass --install <folder> or set {INSTALL_ENV} \
                 to the installation folder (or its Program folder)"
            ),
            Self::SdkNotFound { path } => {
                write!(f, "the help folder {} does not exist", path.display())
            }
            Self::NotExtractedHelp { path, has_compiled_help: true } => write!(
                f,
                "{} holds the compiled help file but no extracted help pages; this version only \
                 reads an already extracted help folder (the .html pages and the .hhc contents \
                 file, or a folder whose {HELP_CHILD} child holds them)",
                path.display()
            ),
            Self::NotExtractedHelp { path, has_compiled_help: false } => write!(
                f,
                "{} is not an extracted help folder: expected .html pages and an .hhc contents \
                 file in it or in its {HELP_CHILD} child, or API_Samples/Samples",
                path.display()
            ),
        }
    }
}

impl std::error::Error for PathError {}

/// The index file to use, and where that choice came from.
///
/// # Errors
///
/// [`PathError::NoDataDir`] when no option or variable names the index and the per-user data
/// folder is unknown.
pub fn index_path(flag: Option<&Path>, env: &dyn Env) -> Result<(PathBuf, Origin), PathError> {
    if let Some(path) = flag {
        return Ok((path.to_path_buf(), Origin::Flag));
    }
    if let Some(path) = non_empty(env, INDEX_ENV) {
        return Ok((PathBuf::from(path), Origin::Env));
    }
    default_index_path(env, cfg!(windows)).map(|p| (p, Origin::Default))
}

/// The per-user default index path: `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` on Windows;
/// elsewhere `$XDG_DATA_HOME/solidedge-mcp-rs/index.db`, else
/// `$HOME/.local/share/solidedge-mcp-rs/index.db`.
///
/// # Errors
///
/// [`PathError::NoDataDir`] when the variables are unset.
pub fn default_index_path(env: &dyn Env, windows: bool) -> Result<PathBuf, PathError> {
    let base = if windows {
        non_empty(env, "LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or(PathError::NoDataDir { tried: "LOCALAPPDATA is" })?
    } else if let Some(xdg) = non_empty(env, "XDG_DATA_HOME") {
        PathBuf::from(xdg)
    } else {
        non_empty(env, "HOME")
            .map(|home| PathBuf::from(home).join(".local").join("share"))
            .ok_or(PathError::NoDataDir { tried: "neither XDG_DATA_HOME nor HOME is" })?
    };
    Ok(base.join(DATA_DIR_NAME).join(INDEX_FILE_NAME))
}

/// The `Program` folder for an installation path: `path/Program` when that is a folder (the
/// installation root was given), else `path` itself when it is a folder.
///
/// # Errors
///
/// [`PathError::InstallNotFound`] when `path` is not a folder.
pub fn program_dir(path: &Path) -> Result<PathBuf, PathError> {
    let program = path.join("Program");
    if program.is_dir() {
        Ok(program)
    } else if path.is_dir() {
        Ok(path.to_path_buf())
    } else {
        Err(PathError::InstallNotFound { path: path.to_path_buf() })
    }
}

/// The installation the user named, if any: `--install`, else `SE_MCP_INSTALL`. `None` means
/// "ask the registry".
#[must_use]
pub fn named_install(flag: Option<&Path>, env: &dyn Env) -> Option<(PathBuf, Origin)> {
    if let Some(path) = flag {
        return Some((path.to_path_buf(), Origin::Flag));
    }
    non_empty(env, INSTALL_ENV).map(|p| (PathBuf::from(p), Origin::Env))
}

/// The help folder the user named, if any: `--sdk`, else `SE_MCP_SDK`.
#[must_use]
pub fn named_sdk(flag: Option<&Path>, env: &dyn Env) -> Option<(PathBuf, Origin)> {
    if let Some(path) = flag {
        return Some((path.to_path_buf(), Origin::Flag));
    }
    non_empty(env, SDK_ENV).map(|p| (PathBuf::from(p), Origin::Env))
}

/// The help sources found under a named folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HelpSources {
    /// The folder holding the `.html` pages.
    pub pages: Option<PathBuf>,
    /// The `.hhc` contents file.
    pub contents: Option<PathBuf>,
    /// The samples folder (the one holding `cs` / `vb`).
    pub samples: Option<PathBuf>,
}

impl HelpSources {
    /// Nothing was found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pages.is_none() && self.contents.is_none() && self.samples.is_none()
    }
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// The files directly in `dir`, sorted; empty when it cannot be listed.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// `dir`'s contents file and whether it holds help pages.
fn help_in(dir: &Path) -> (Option<PathBuf>, bool) {
    let files = files_in(dir);
    let contents = files.iter().find(|p| has_extension(p, "hhc")).cloned();
    let pages = files.iter().any(|p| has_extension(p, "html") || has_extension(p, "htm"));
    (contents, pages)
}

/// Find the extracted help and the samples under `path`.
///
/// The help folder is `path` itself when it holds `.html` pages or an `.hhc` file, else its
/// `chm_extract` child when that does. Samples are `API_Samples/Samples` in `path`, else next
/// to the help folder (in its parent).
///
/// # Errors
///
/// [`PathError::SdkNotFound`] when `path` is not a folder, [`PathError::NotExtractedHelp`] when
/// nothing usable is there.
pub fn find_help(path: &Path) -> Result<HelpSources, PathError> {
    if !path.is_dir() {
        return Err(PathError::SdkNotFound { path: path.to_path_buf() });
    }
    let mut sources = HelpSources::default();
    for dir in [path.to_path_buf(), path.join(HELP_CHILD)] {
        let (contents, pages) = help_in(&dir);
        if contents.is_some() || pages {
            sources.pages = pages.then(|| dir.clone());
            sources.contents = contents;
            break;
        }
    }
    let mut sample_roots = vec![path.to_path_buf()];
    if let Some(parent) = sources.pages.as_deref().and_then(Path::parent) {
        sample_roots.push(parent.to_path_buf());
    }
    sources.samples = sample_roots
        .iter()
        .map(|root| root.join("API_Samples").join("Samples"))
        .find(|dir| dir.is_dir());
    if sources.is_empty() {
        let has_compiled_help = files_in(path).iter().any(|p| has_extension(p, "chm"));
        return Err(PathError::NotExtractedHelp { path: path.to_path_buf(), has_compiled_help });
    }
    Ok(sources)
}

/// The last component of a path, for messages that should not show a whole user path.
#[must_use]
pub fn last_component(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("solidedge-mcp-paths-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn index_flag_beats_env_beats_default() {
        let env = &FixedEnv(&[("SE_MCP_INDEX", "/env/index.db"), ("LOCALAPPDATA", "/l")]);
        let flag = PathBuf::from("/flag/index.db");
        assert_eq!(index_path(Some(&flag), env).unwrap(), (flag.clone(), Origin::Flag));
        assert_eq!(index_path(None, env).unwrap(), (PathBuf::from("/env/index.db"), Origin::Env));
        // An empty variable counts as unset.
        let env = &FixedEnv(&[("SE_MCP_INDEX", ""), ("LOCALAPPDATA", "/l"), ("HOME", "/h")]);
        let (path, origin) = index_path(None, env).unwrap();
        assert_eq!(origin, Origin::Default);
        assert!(path.ends_with("solidedge-mcp-rs/index.db"), "{}", path.display());
    }

    #[test]
    fn default_index_per_platform() {
        let env = &FixedEnv(&[
            ("LOCALAPPDATA", "/local"),
            ("XDG_DATA_HOME", "/xdg"),
            ("HOME", "/home/u"),
        ]);
        assert_eq!(
            default_index_path(env, true).unwrap(),
            PathBuf::from("/local").join("solidedge-mcp-rs").join("index.db")
        );
        assert_eq!(
            default_index_path(env, false).unwrap(),
            PathBuf::from("/xdg").join("solidedge-mcp-rs").join("index.db")
        );
        let env = &FixedEnv(&[("HOME", "/home/u"), ("XDG_DATA_HOME", "")]);
        assert_eq!(
            default_index_path(env, false).unwrap(),
            PathBuf::from("/home/u")
                .join(".local")
                .join("share")
                .join("solidedge-mcp-rs")
                .join("index.db")
        );
        let env = &FixedEnv(&[("HOME", "/home/u")]);
        assert_eq!(
            default_index_path(env, true),
            Err(PathError::NoDataDir { tried: "LOCALAPPDATA is" })
        );
        let env = &FixedEnv(&[]);
        assert_eq!(
            default_index_path(env, false),
            Err(PathError::NoDataDir { tried: "neither XDG_DATA_HOME nor HOME is" })
        );
    }

    #[test]
    fn install_and_sdk_precedence() {
        let env = &FixedEnv(&[("SE_MCP_INSTALL", "/env/se"), ("SE_MCP_SDK", "/env/sdk")]);
        let flag = PathBuf::from("/flag");
        assert_eq!(named_install(Some(&flag), env), Some((flag.clone(), Origin::Flag)));
        assert_eq!(named_install(None, env), Some((PathBuf::from("/env/se"), Origin::Env)));
        assert_eq!(named_sdk(Some(&flag), env), Some((flag.clone(), Origin::Flag)));
        assert_eq!(named_sdk(None, env), Some((PathBuf::from("/env/sdk"), Origin::Env)));
        let env = &FixedEnv(&[("SE_MCP_INSTALL", ""), ("SE_MCP_SDK", "")]);
        assert_eq!(named_install(None, env), None);
        assert_eq!(named_sdk(None, env), None);
    }

    #[test]
    fn program_dir_accepts_root_or_program() {
        let root = scratch("program");
        let program = root.join("Program");
        fs::create_dir_all(&program).unwrap();
        assert_eq!(program_dir(&root).unwrap(), program);
        assert_eq!(program_dir(&program).unwrap(), program);
        let missing = root.join("missing");
        assert_eq!(program_dir(&missing), Err(PathError::InstallNotFound { path: missing }));
    }

    #[test]
    fn finds_help_in_the_folder_or_its_child() {
        // The folder itself holds the pages; samples next to it.
        let root = scratch("help-direct");
        let help = root.join("pages");
        fs::create_dir_all(&help).unwrap();
        fs::write(help.join("A.html"), "x").unwrap();
        fs::write(help.join("b.hhc"), "x").unwrap();
        fs::create_dir_all(root.join("API_Samples").join("Samples")).unwrap();
        let found = find_help(&help).unwrap();
        assert_eq!(found.pages.as_deref(), Some(help.as_path()));
        assert_eq!(found.contents, Some(help.join("b.hhc")));
        assert_eq!(found.samples, Some(root.join("API_Samples").join("Samples")));

        // A folder with samples only: no help, but samples are enough to proceed.
        let found = find_help(&root).unwrap();
        assert_eq!(found.pages, None);
        assert_eq!(found.samples, Some(root.join("API_Samples").join("Samples")));

        // The SDK-style folder with a chm_extract child and samples inside.
        let sdk = scratch("help-child");
        let child = sdk.join("chm_extract");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("A.htm"), "x").unwrap();
        fs::create_dir_all(sdk.join("API_Samples").join("Samples")).unwrap();
        let found = find_help(&sdk).unwrap();
        assert_eq!(found.pages.as_deref(), Some(child.as_path()));
        assert_eq!(found.contents, None);
        assert_eq!(found.samples, Some(sdk.join("API_Samples").join("Samples")));
    }

    #[test]
    fn help_errors_are_typed() {
        let root = scratch("help-errors");
        let missing = root.join("missing");
        assert_eq!(find_help(&missing), Err(PathError::SdkNotFound { path: missing }));
        assert_eq!(
            find_help(&root),
            Err(PathError::NotExtractedHelp { path: root.clone(), has_compiled_help: false })
        );
        fs::write(root.join("help.CHM"), "x").unwrap();
        let err = find_help(&root).unwrap_err();
        assert_eq!(
            err,
            PathError::NotExtractedHelp { path: root.clone(), has_compiled_help: true }
        );
        assert!(err.to_string().contains("no extracted help pages"), "{err}");
    }

    #[test]
    fn last_component_only() {
        assert_eq!(last_component(Path::new("/a/b/Program")), "Program");
        assert_eq!(last_component(Path::new("/")), "/");
    }
}
