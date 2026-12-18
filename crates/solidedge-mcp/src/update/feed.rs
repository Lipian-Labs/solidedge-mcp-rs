// SPDX-License-Identifier: MIT OR Apache-2.0
//! The release feed: GitHub's "latest release" document, read into the facts the update
//! commands use, and the names of the two assets a release carries.
//!
//! Only the fields below are read; everything else in the document is ignored. A draft or a
//! pre-release is refused even though the `latest` endpoint never returns one.

use std::fmt;

use serde::Deserialize;

use super::version::Version;

/// The feed: the latest published release of this project, from GitHub's public API.
pub const FEED_URL: &str =
    "https://api.github.com/repos/Lipian-Labs/solidedge-mcp-rs/releases/latest";

/// The `Accept` header GitHub's API asks for.
pub const FEED_ACCEPT: &str = "application/vnd.github+json";

/// The release as the feed has it; only the fields used.
#[derive(Debug, Deserialize)]
struct ReleaseJson {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

/// One asset as the feed has it.
#[derive(Debug, Deserialize)]
struct AssetJson {
    name: String,
    browser_download_url: String,
}

/// One file attached to a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// The file name.
    pub name: String,
    /// Where to download it.
    pub url: String,
}

/// The latest release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The tag, as published (`v1.2.3`).
    pub tag: String,
    /// The attached files.
    pub assets: Vec<Asset>,
}

impl Release {
    /// The asset named exactly `name`.
    #[must_use]
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// Why the feed gave no usable release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    /// The document is not the JSON of a release.
    NotARelease(String),
    /// The release is a draft.
    Draft,
    /// The release is a pre-release.
    PreRelease,
}

impl fmt::Display for FeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotARelease(reason) => {
                write!(f, "the release feed did not answer with a release ({reason})")
            }
            Self::Draft => f.write_str("the latest release is a draft, which is ignored"),
            Self::PreRelease => {
                f.write_str("the latest release is a pre-release, which is ignored")
            }
        }
    }
}

impl std::error::Error for FeedError {}

/// Reads the feed document.
///
/// # Errors
///
/// [`FeedError`] for a document that is not a release, a draft or a pre-release.
pub fn parse_release(json: &str) -> Result<Release, FeedError> {
    let release: ReleaseJson =
        serde_json::from_str(json).map_err(|err| FeedError::NotARelease(err.to_string()))?;
    if release.draft {
        return Err(FeedError::Draft);
    }
    if release.prerelease {
        return Err(FeedError::PreRelease);
    }
    let assets = release
        .assets
        .into_iter()
        .map(|asset| Asset { name: asset.name, url: asset.browser_download_url })
        .collect();
    Ok(Release { tag: release.tag_name, assets })
}

/// The package of a version: `solidedge-mcp-<version>-x64.msi` (`release.yml`).
#[must_use]
pub fn msi_name(version: Version) -> String {
    format!("solidedge-mcp-{version}-x64.msi")
}

/// The checksum file of a version: the package's name and `.sha256`.
#[must_use]
pub fn checksum_name(version: Version) -> String {
    format!("{}.sha256", msi_name(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A trimmed copy of the shape GitHub returns, with invented values.
    const LATEST: &str = r#"{
        "url": "https://api.github.com/repos/o/r/releases/1",
        "tag_name": "v1.2.3",
        "name": "1.2.3",
        "draft": false,
        "prerelease": false,
        "published_at": "2026-01-15T09:30:00Z",
        "assets": [
            {"name": "solidedge-mcp-1.2.3-x64.msi", "size": 4000000,
             "browser_download_url": "https://github.com/o/r/releases/download/v1.2.3/solidedge-mcp-1.2.3-x64.msi"},
            {"name": "solidedge-mcp-1.2.3-x64.msi.sha256", "size": 95,
             "browser_download_url": "https://github.com/o/r/releases/download/v1.2.3/solidedge-mcp-1.2.3-x64.msi.sha256"}
        ]
    }"#;

    #[test]
    fn a_published_release_gives_its_tag_and_assets() {
        let release = parse_release(LATEST).unwrap();
        assert_eq!(release.tag, "v1.2.3");
        assert_eq!(release.assets.len(), 2);
        let msi = release.asset("solidedge-mcp-1.2.3-x64.msi").unwrap();
        assert!(msi.url.ends_with("/v1.2.3/solidedge-mcp-1.2.3-x64.msi"));
        assert!(release.asset("solidedge-mcp-1.2.3-X64.MSI").is_none(), "names match exactly");
    }

    #[test]
    fn drafts_and_pre_releases_are_ignored() {
        let draft = LATEST.replace(r#""draft": false"#, r#""draft": true"#);
        assert_eq!(parse_release(&draft), Err(FeedError::Draft));
        let pre = LATEST.replace(r#""prerelease": false"#, r#""prerelease": true"#);
        assert_eq!(parse_release(&pre), Err(FeedError::PreRelease));
    }

    #[test]
    fn missing_optional_fields_default() {
        let release = parse_release(r#"{"tag_name": "v0.1.0"}"#).unwrap();
        assert_eq!(release, Release { tag: "v0.1.0".to_owned(), assets: Vec::new() });
    }

    #[test]
    fn other_documents_are_not_releases() {
        for json in [
            "",
            "[]",
            r#"{"message": "Not Found", "documentation_url": "https://docs.github.com"}"#,
            r#"{"tag_name": 5}"#,
            r#"{"tag_name": "v1.0.0", "assets": [{"name": "a"}]}"#,
        ] {
            assert!(matches!(parse_release(json), Err(FeedError::NotARelease(_))), "{json}");
        }
    }

    #[test]
    fn asset_names_follow_the_release_workflow() {
        let version = Version::parse("0.2.0").unwrap();
        assert_eq!(msi_name(version), "solidedge-mcp-0.2.0-x64.msi");
        assert_eq!(checksum_name(version), "solidedge-mcp-0.2.0-x64.msi.sha256");
    }
}
