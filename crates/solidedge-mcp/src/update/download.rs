// SPDX-License-Identifier: MIT OR Apache-2.0
//! Downloading a release's package and checksum into a folder of this run, and verifying it.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::feed::{Asset, Release, checksum_name, msi_name};
use super::http::Fetch;
use super::origin::AllowList;
use super::verify::{Rejected, Verified, parse_checksum_file, verify_package};
use super::version::Version;

/// The largest checksum file downloaded, in bytes (1 KiB).
pub const MAX_CHECKSUM_BYTES: u64 = 1024;
/// The largest package downloaded, in bytes (200 MiB).
pub const MAX_PACKAGE_BYTES: u64 = 209_715_200;
/// How many folder names are tried before giving up.
const MAX_NAME_TRIES: u32 = 1000;

/// The two assets of a release, checked against the allow-list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assets {
    /// The package.
    pub msi: Asset,
    /// Its checksum file.
    pub checksum: Asset,
}

/// Finds the package and checksum of `version` in `release` by their exact names; both must
/// be downloadable from where `allow` allows.
///
/// # Errors
///
/// A message naming the missing asset or the refused address.
pub fn find_assets(
    release: &Release,
    version: Version,
    allow: &AllowList,
) -> Result<Assets, String> {
    let pick = |name: String| {
        let asset = release
            .asset(&name)
            .ok_or_else(|| format!("the release {} has no file named {name}", release.tag))?;
        if !allow.allows(&asset.url) {
            return Err(format!(
                "{name} is offered from {}, which is not one of the allowed hosts; nothing was \
                 downloaded",
                asset.url
            ));
        }
        Ok(asset.clone())
    };
    Ok(Assets { msi: pick(msi_name(version))?, checksum: pick(checksum_name(version))? })
}

/// Creates a new folder `solidedge-mcp-update-<process>-<n>` under `base` for this run.
///
/// # Errors
///
/// A message when no folder can be created.
pub fn new_run_dir(base: &Path) -> Result<PathBuf, String> {
    let process = std::process::id();
    for number in 0..MAX_NAME_TRIES {
        let path = base.join(format!("solidedge-mcp-update-{process}-{number}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("cannot create {}: {err}", path.display())),
        }
    }
    Err(format!("no free folder name under {}", base.display()))
}

/// The result of downloading and verifying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Downloaded {
    /// The package passed; it is at `path`.
    Verified {
        /// The package file.
        path: PathBuf,
        /// What it passed.
        verified: Verified,
    },
    /// The package must not be run; what became of the file.
    Rejected {
        /// Why it must not be run.
        rejected: Rejected,
        /// Whether it was deleted.
        cleanup: Cleanup,
    },
}

/// What became of a rejected package file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleanup {
    /// It was deleted.
    Deleted,
    /// It could not be deleted: it is still at `path`.
    Kept {
        /// Where the file is.
        path: PathBuf,
        /// Why it could not be deleted.
        reason: String,
    },
}

/// Downloads the checksum file and the package of `assets` into `dir` and verifies the package.
/// A rejected package is deleted, and the answer says whether that worked.
///
/// # Errors
///
/// A message when a download fails or the checksum file does not parse.
pub fn fetch_verified(
    fetch: &dyn Fetch,
    assets: &Assets,
    dir: &Path,
) -> Result<Downloaded, String> {
    let checksum_path = dir.join(&assets.checksum.name);
    fetch
        .get_file(&assets.checksum.url, &checksum_path, MAX_CHECKSUM_BYTES)
        .map_err(|err| format!("downloading {} failed: {err}", assets.checksum.name))?;
    let text = std::fs::read_to_string(&checksum_path)
        .map_err(|err| format!("cannot read {}: {err}", checksum_path.display()))?;
    let expected = parse_checksum_file(&text, &assets.msi.name)?;
    let path = dir.join(&assets.msi.name);
    fetch
        .get_file(&assets.msi.url, &path, MAX_PACKAGE_BYTES)
        .map_err(|err| format!("downloading {} failed: {err}", assets.msi.name))?;
    match verify_package(&path, &expected) {
        Ok(verified) => Ok(Downloaded::Verified { path, verified }),
        Err(rejected) => {
            // Never leave a package that failed its check where it could be run by hand.
            let cleanup = match std::fs::remove_file(&path) {
                Ok(()) => Cleanup::Deleted,
                Err(err) => Cleanup::Kept { path, reason: err.to_string() },
            };
            Ok(Downloaded::Rejected { rejected, cleanup })
        }
    }
}
