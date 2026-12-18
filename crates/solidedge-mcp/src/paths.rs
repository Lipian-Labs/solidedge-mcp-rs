// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where things are: the index file, the Solid Edge installation, the optional SDK home, the
//! per-user SDK fallback folder and the cache of decompiled help.
//!
//! Everything here is pure apart from file-system existence checks: the environment is passed in
//! through [`Env`], so precedence rules are unit-tested with an injected environment.
//!
//! - Index: `--index <path>` > `SE_MCP_INDEX` > the per-user default ([`default_index_path`]).
//! - Installation: `--install <path>` > `SE_MCP_INSTALL` > the registry (through
//!   [`Env::registry_install_root`]). An installation root or its `Program` folder is accepted.
//! - SDK: `--sdk <path>` > `SE_MCP_SDK` > `<install root>\SDK` when it holds a part > the
//!   per-user SDK folder ([`user_sdk_home`]) when it holds a part > none ([`locate_sdk`]). An
//!   explicit path that does not exist is an error for the caller, never a silent fallback.
//! - Help cache: `SE_MCP_HELP_CACHE` > `help-cache` in the per-user data folder
//!   ([`help_cache_dir`]), next to the default index.
//!
//! An environment variable set to an empty string counts as unset.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use se_index::sdk::{SdkHome, SdkLocation};

/// Names the index file, overriding the per-user default.
pub const INDEX_ENV: &str = "SE_MCP_INDEX";
/// Names the Solid Edge installation (its root or its `Program` folder).
pub const INSTALL_ENV: &str = "SE_MCP_INSTALL";
/// Names the SDK: its home, a folder holding it, the help file, or an extracted help folder.
pub const SDK_ENV: &str = "SE_MCP_SDK";
/// Names the folder decompiled help is cached in, overriding the per-user default.
pub const HELP_CACHE_ENV: &str = "SE_MCP_HELP_CACHE";
/// The folder under the per-user data folder that holds the index.
pub const DATA_DIR_NAME: &str = "solidedge-mcp-rs";
/// The index file name.
pub const INDEX_FILE_NAME: &str = "index.db";
/// The folder under the per-user data folder that caches decompiled help.
pub const HELP_CACHE_DIR_NAME: &str = "help-cache";
/// The per-user SDK home under the per-user data folder, used when the installation folder is
/// not writable.
pub const USER_SDK_DIR_NAME: &str = "SDK";

/// Reads environment variables. [`ProcessEnv`] reads the real ones; tests pass a map.
pub trait Env {
    /// The value of `key`, `None` when unset.
    fn var(&self, key: &str) -> Option<OsString>;

    /// The installation root the system knows (the registry on Windows), asked only when neither
    /// `--install` nor `SE_MCP_INSTALL` names one. `None` by default, so tests are hermetic.
    fn registry_install_root(&self) -> Option<PathBuf> {
        None
    }

    /// Whether the drive with letter `letter` is a network drive, as Windows reports it. `false`
    /// by default, so tests are hermetic.
    fn is_remote_drive(&self, _letter: char) -> bool {
        false
    }
}

/// The process environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, key: &str) -> Option<OsString> {
        std::env::var_os(key)
    }

    fn registry_install_root(&self) -> Option<PathBuf> {
        // `find_install_root` reads SE_MCP_INSTALL first; callers ask only when it is unset or
        // empty, and an empty value makes it fall through to the registry as well.
        se_com::typelib::find_install_root()
    }

    fn is_remote_drive(&self, letter: char) -> bool {
        se_com::volume::drive_kind(letter) == se_com::volume::DriveKind::Remote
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
    /// The SDK path given (`--sdk` or `SE_MCP_SDK`) does not exist.
    SdkNotFound {
        /// The path as given.
        path: PathBuf,
        /// Where it came from.
        origin: Origin,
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
            Self::SdkNotFound { path, origin } => {
                let named = if *origin == Origin::Env { SDK_ENV } else { "--sdk" };
                write!(
                    f,
                    "the SDK path {} (from {named}) does not exist; fix it, or drop {named} to \
                     look in the installation's SDK folder",
                    path.display()
                )
            }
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
    default_index_path(env).map(|p| (p, Origin::Default))
}

/// The per-user data folder: `%LOCALAPPDATA%\solidedge-mcp-rs`.
///
/// # Errors
///
/// [`PathError::NoDataDir`] when `LOCALAPPDATA` is unset.
pub fn data_dir(env: &dyn Env) -> Result<PathBuf, PathError> {
    non_empty(env, "LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join(DATA_DIR_NAME))
        .ok_or(PathError::NoDataDir { tried: "LOCALAPPDATA is" })
}

/// The per-user default index path: `index.db` in the [`data_dir`].
///
/// # Errors
///
/// [`PathError::NoDataDir`] when `LOCALAPPDATA` is unset.
pub fn default_index_path(env: &dyn Env) -> Result<PathBuf, PathError> {
    data_dir(env).map(|dir| dir.join(INDEX_FILE_NAME))
}

/// The folder decompiled help is cached in: `SE_MCP_HELP_CACHE`, else `help-cache` in the
/// [`data_dir`], next to the default index.
///
/// # Errors
///
/// [`PathError::NoDataDir`] when neither is known.
pub fn help_cache_dir(env: &dyn Env) -> Result<PathBuf, PathError> {
    if let Some(path) = non_empty(env, HELP_CACHE_ENV) {
        return Ok(PathBuf::from(path));
    }
    data_dir(env).map(|dir| dir.join(HELP_CACHE_DIR_NAME))
}

/// The per-user SDK home: `SDK` in the [`data_dir`]. It is looked at after
/// `<install root>\SDK`, and `sdk install` falls back to it when the installation folder is not
/// writable.
///
/// # Errors
///
/// [`PathError::NoDataDir`] when the data folder is unknown.
pub fn user_sdk_home(env: &dyn Env) -> Result<PathBuf, PathError> {
    data_dir(env).map(|dir| dir.join(USER_SDK_DIR_NAME))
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

/// The SDK path the user named, if any: `--sdk`, else `SE_MCP_SDK`.
#[must_use]
pub fn named_sdk(flag: Option<&Path>, env: &dyn Env) -> Option<(PathBuf, Origin)> {
    if let Some(path) = flag {
        return Some((path.to_path_buf(), Origin::Flag));
    }
    non_empty(env, SDK_ENV).map(|p| (PathBuf::from(p), Origin::Env))
}

/// The installation root for a path naming the installation: `path` when it holds a `Program`
/// folder, its parent when `path` is the `Program` folder itself, else `path`.
#[must_use]
pub fn install_root(path: &Path) -> PathBuf {
    if path.join("Program").is_dir() {
        return path.to_path_buf();
    }
    let is_program = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Program"));
    match path.parent() {
        // A bare `Program`: the installation is the current folder.
        Some(parent) if is_program && parent.as_os_str().is_empty() => PathBuf::from("."),
        Some(parent) if is_program => parent.to_path_buf(),
        _ => path.to_path_buf(),
    }
}

/// The installation root for the SDK lookup: `--install` or `SE_MCP_INSTALL` (made a root with
/// [`install_root`]), else, when `ask_registry`, what [`Env::registry_install_root`] knows.
#[must_use]
pub fn sdk_install_root(flag: Option<&Path>, env: &dyn Env, ask_registry: bool) -> Option<PathBuf> {
    match named_install(flag, env) {
        Some((path, _)) => Some(install_root(&path)),
        None if ask_registry => env.registry_install_root(),
        None => None,
    }
}

/// Find the SDK home: `--sdk` / `SE_MCP_SDK`, else `<install_root>\SDK`, else the per-user SDK
/// folder, else none.
///
/// # Errors
///
/// [`PathError::SdkNotFound`] when the explicit path does not exist: a typo must not quietly
/// produce an index without the SDK.
pub fn locate_sdk(
    flag: Option<&Path>,
    env: &dyn Env,
    install_root: Option<&Path>,
) -> Result<SdkLocation, PathError> {
    let named = named_sdk(flag, env);
    let fallback = user_sdk_home(env).ok();
    let location = SdkHome::locate(
        named.as_ref().map(|(p, _)| p.as_path()),
        install_root,
        fallback.as_deref(),
    );
    match (location, named) {
        (SdkLocation::ExplicitMissing { path }, Some((_, origin))) => {
            Err(PathError::SdkNotFound { path, origin })
        }
        (SdkLocation::ExplicitMissing { path }, None) => {
            Err(PathError::SdkNotFound { path, origin: Origin::Flag })
        }
        (location, _) => Ok(location),
    }
}

/// Whether `path` is, or may be, on another computer: anything but a drive letter (`X:`), so a
/// UNC or device path (two leading slashes of either kind) and every odd form count as network,
/// to be safe; and a drive letter that `is_remote_drive` reports as a network drive.
#[must_use]
pub fn on_network(path: &str, is_remote_drive: impl Fn(char) -> bool) -> bool {
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => is_remote_drive(letter),
        _ => true,
    }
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
    use crate::scratch::Scratch;
    use std::fs;

    /// A fresh folder of one test (created) and its path; the guard removes it when dropped.
    fn scratch(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(&format!("paths-{name}"));
        let dir = scratch.path().to_path_buf();
        (scratch, dir)
    }

    #[test]
    fn index_flag_beats_env_beats_default() {
        let env = &FixedEnv(&[("SE_MCP_INDEX", "/env/index.db"), ("LOCALAPPDATA", "/l")]);
        let flag = PathBuf::from("/flag/index.db");
        assert_eq!(index_path(Some(&flag), env).unwrap(), (flag.clone(), Origin::Flag));
        assert_eq!(index_path(None, env).unwrap(), (PathBuf::from("/env/index.db"), Origin::Env));
        // An empty variable counts as unset.
        let env = &FixedEnv(&[("SE_MCP_INDEX", ""), ("LOCALAPPDATA", "/l")]);
        let (path, origin) = index_path(None, env).unwrap();
        assert_eq!(origin, Origin::Default);
        assert!(path.ends_with("solidedge-mcp-rs/index.db"), "{}", path.display());
    }

    #[test]
    fn default_index_is_in_the_local_app_data_folder() {
        let env = &FixedEnv(&[("LOCALAPPDATA", "/local")]);
        assert_eq!(
            default_index_path(env).unwrap(),
            PathBuf::from("/local").join("solidedge-mcp-rs").join("index.db")
        );
        for env in [&FixedEnv(&[("LOCALAPPDATA", "")]), &FixedEnv(&[])] {
            assert_eq!(
                default_index_path(env),
                Err(PathError::NoDataDir { tried: "LOCALAPPDATA is" })
            );
        }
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
        let (_scratch, root) = scratch("program");
        let program = root.join("Program");
        fs::create_dir_all(&program).unwrap();
        assert_eq!(program_dir(&root).unwrap(), program);
        assert_eq!(program_dir(&program).unwrap(), program);
        let missing = root.join("missing");
        assert_eq!(program_dir(&missing), Err(PathError::InstallNotFound { path: missing }));
    }

    #[test]
    fn install_root_from_root_or_program() {
        let (_scratch, root) = scratch("install-root");
        let program = root.join("Program");
        fs::create_dir_all(&program).unwrap();
        assert_eq!(install_root(&root), root);
        assert_eq!(install_root(&program), root);
        // A bare `Program` (relative to the current folder) means the current folder.
        assert_eq!(install_root(Path::new("Program")), PathBuf::from("."));
        assert_eq!(install_root(Path::new("./Program")), PathBuf::from("."));
        assert_eq!(install_root(Path::new("program")), PathBuf::from("."));
        // A folder that is neither is taken as the root.
        let other = root.join("Elsewhere");
        assert_eq!(install_root(&other), other);
    }

    #[test]
    fn help_cache_and_user_sdk_live_in_the_data_folder() {
        let env = &FixedEnv(&[("LOCALAPPDATA", "/l")]);
        let data = PathBuf::from("/l").join("solidedge-mcp-rs");
        assert_eq!(help_cache_dir(env).unwrap(), data.join("help-cache"));
        assert_eq!(user_sdk_home(env).unwrap(), data.join("SDK"));
        let env = &FixedEnv(&[("LOCALAPPDATA", "/l"), ("SE_MCP_HELP_CACHE", "/cache")]);
        assert_eq!(help_cache_dir(env).unwrap(), PathBuf::from("/cache"));
        assert!(help_cache_dir(&FixedEnv(&[])).is_err());
    }

    #[test]
    fn sdk_lookup_order_and_explicit_missing() {
        let (_scratch, dir) = scratch("sdk-lookup");
        let data = dir.join("data");
        let install = dir.join("install");
        let explicit = dir.join("explicit");
        fs::create_dir_all(&explicit).unwrap();
        fs::create_dir_all(&install).unwrap();
        let data_s = data.to_str().unwrap().to_owned();
        let env = FixedEnv(&[("LOCALAPPDATA", &data_s)]);
        let user = data.join("solidedge-mcp-rs").join("SDK");

        // Nothing exists: both candidates are reported as tried, in order.
        assert_eq!(
            locate_sdk(None, &env, Some(&install)).unwrap(),
            SdkLocation::NotFound { tried: vec![install.join("SDK"), user.clone()] }
        );
        // An existing but empty per-user folder is passed over; it counts once it holds a part.
        fs::create_dir_all(&user).unwrap();
        assert!(matches!(
            locate_sdk(None, &env, Some(&install)).unwrap(),
            SdkLocation::NotFound { .. }
        ));
        fs::create_dir_all(user.join("API_Samples")).unwrap();
        assert_eq!(
            locate_sdk(None, &env, Some(&install)).unwrap(),
            SdkLocation::Found {
                home: user.clone(),
                source: se_index::sdk::SdkSource::UserFallback
            }
        );
        // The installation's SDK folder beats it once it holds a part; a readme alone (what Solid
        // Edge creates) does not count.
        fs::create_dir_all(install.join("SDK")).unwrap();
        fs::write(install.join("SDK").join("Readme.txt"), "x").unwrap();
        assert_eq!(locate_sdk(None, &env, Some(&install)).unwrap().home(), Some(user.as_path()));
        fs::create_dir_all(install.join("SDK").join("Advanced")).unwrap();
        assert_eq!(
            locate_sdk(None, &env, Some(&install)).unwrap(),
            SdkLocation::Found {
                home: install.join("SDK"),
                source: se_index::sdk::SdkSource::InstallRoot
            }
        );
        // An explicit path beats everything.
        assert_eq!(
            locate_sdk(Some(&explicit), &env, Some(&install)).unwrap(),
            SdkLocation::Found {
                home: explicit.clone(),
                source: se_index::sdk::SdkSource::Explicit
            }
        );
        // An explicit path that does not exist is an error naming it, never a fallback.
        let missing = dir.join("typo");
        let err = locate_sdk(Some(&missing), &env, Some(&install)).unwrap_err();
        assert_eq!(err, PathError::SdkNotFound { path: missing.clone(), origin: Origin::Flag });
        assert!(err.to_string().contains("typo"), "{err}");
        assert!(err.to_string().contains("(from --sdk) does not exist"), "{err}");
        let missing_s = missing.to_str().unwrap().to_owned();
        let env = FixedEnv(&[("LOCALAPPDATA", &data_s), ("SE_MCP_SDK", &missing_s)]);
        let err = locate_sdk(None, &env, Some(&install)).unwrap_err();
        assert!(err.to_string().contains("(from SE_MCP_SDK) does not exist"), "{err}");
    }

    #[test]
    fn sdk_install_root_asks_the_registry_only_when_allowed() {
        struct Registry;
        impl Env for Registry {
            fn var(&self, _: &str) -> Option<OsString> {
                None
            }
            fn registry_install_root(&self) -> Option<PathBuf> {
                Some(PathBuf::from("/registry"))
            }
        }
        assert_eq!(sdk_install_root(None, &Registry, true), Some(PathBuf::from("/registry")));
        assert_eq!(sdk_install_root(None, &Registry, false), None);
        let flag = PathBuf::from("/flag");
        assert_eq!(sdk_install_root(Some(&flag), &Registry, true), Some(flag));
        assert_eq!(sdk_install_root(None, &FixedEnv(&[]), true), None);
    }

    #[test]
    fn network_paths_and_drives() {
        let remote = |letter: char| letter.eq_ignore_ascii_case(&'n');
        assert!(on_network(r"\\srv\share\audit", remote));
        assert!(on_network("//srv/share/audit", remote));
        assert!(on_network(r"\\?\C:\audit", remote));
        assert!(on_network(r"\\.\pipe\x", remote));
        assert!(on_network(r"n:\audit", remote));
        assert!(!on_network(r"C:\audit", remote));
        assert!(on_network("odd", remote), "an unknown form counts as network");
    }

    #[test]
    fn last_component_only() {
        assert_eq!(last_component(Path::new("/a/b/Program")), "Program");
        assert_eq!(last_component(Path::new("/")), "/");
    }
}
