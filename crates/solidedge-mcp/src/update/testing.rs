// SPDX-License-Identifier: MIT OR Apache-2.0
//! In-memory stand-ins for the network and for Windows Installer (test code only).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use super::http::{Fetch, FetchError};
use super::install::{Invocation, Runner};

/// The feed URL the fakes answer.
pub(crate) const FEED: &str = "https://api.github.com/repos/o/r/releases/latest";

/// SHA-256 of `abc` (FIPS 180-2, appendix B.1): the invented package body.
pub(crate) const ABC_SHA256: &str =
    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// Windows `FILE_SHARE_READ`: others may read the file, but not delete it.
const FILE_SHARE_READ: u32 = 0x1;

/// A fake network: fixed answers by URL, and every URL asked, in order.
#[derive(Debug, Default)]
pub(crate) struct FakeFetch {
    answers: HashMap<String, Result<Vec<u8>, FetchError>>,
    asked: Mutex<Vec<String>>,
    /// The URL whose file is kept open, so it cannot be deleted while the fake lives.
    hold: Option<String>,
    held: Mutex<Vec<File>>,
}

impl FakeFetch {
    /// Answers `url` with `body`.
    pub(crate) fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
        self.answers.insert(url.to_owned(), Ok(body.into()));
        self
    }

    /// Answers `url` with `err`.
    pub(crate) fn failing(mut self, url: &str, err: FetchError) -> Self {
        self.answers.insert(url.to_owned(), Err(err));
        self
    }

    /// Keeps the file downloaded from `url` open without delete sharing, so removing it fails.
    pub(crate) fn holding(mut self, url: &str) -> Self {
        self.hold = Some(url.to_owned());
        self
    }

    /// The URLs asked so far.
    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn answer(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        self.asked.lock().unwrap().push(url.to_owned());
        self.answers.get(url).cloned().unwrap_or(Err(FetchError::Status(404)))
    }
}

impl Fetch for FakeFetch {
    fn get_text(&self, url: &str) -> Result<String, FetchError> {
        self.answer(url).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    fn get_file(&self, url: &str, to: &Path, max_bytes: u64) -> Result<(), FetchError> {
        let bytes = self.answer(url)?;
        if u64::try_from(bytes.len()).unwrap() > max_bytes {
            return Err(FetchError::TooLarge(max_bytes));
        }
        std::fs::write(to, bytes).map_err(|err| FetchError::File(err.to_string()))?;
        if self.hold.as_deref() == Some(url) {
            let file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(to).unwrap();
            self.held.lock().unwrap().push(file);
        }
        Ok(())
    }
}

/// A fake Windows Installer: records each invocation and answers `code`.
#[derive(Debug, Default)]
pub(crate) struct FakeRunner {
    /// The exit code every run returns.
    code: i32,
    ran: Mutex<Vec<Invocation>>,
}

impl FakeRunner {
    /// A runner whose every run exits with `code`.
    pub(crate) fn answering(code: i32) -> Self {
        Self { code, ran: Mutex::default() }
    }

    /// The invocations run so far.
    pub(crate) fn ran(&self) -> Vec<Invocation> {
        self.ran.lock().unwrap().clone()
    }
}

impl Runner for FakeRunner {
    fn run(&self, invocation: &Invocation) -> std::io::Result<Option<i32>> {
        self.ran.lock().unwrap().push(invocation.clone());
        Ok(Some(self.code))
    }
}

/// A feed document for `tag` whose two assets are at `base` + the asset name.
pub(crate) fn release_json(tag: &str, base: &str) -> String {
    let version = tag.trim_start_matches('v');
    let msi = format!("solidedge-mcp-{version}-x64.msi");
    format!(
        r#"{{"tag_name": "{tag}", "draft": false, "prerelease": false, "assets": [
            {{"name": "{msi}", "browser_download_url": "{base}{msi}"}},
            {{"name": "{msi}.sha256", "browser_download_url": "{base}{msi}.sha256"}}
        ]}}"#
    )
}
