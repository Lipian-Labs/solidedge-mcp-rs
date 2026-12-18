// SPDX-License-Identifier: MIT OR Apache-2.0
//! `update check` and `update install --dry-run` end to end over real HTTP, against a minimal
//! stand-in for the release feed on 127.0.0.1 (a hand-written responder on a
//! `std::net::TcpListener`). The feed override `SE_MCP_UPDATE_FEED` is passed in the injected
//! environment, never set on the process. The invented package is the three bytes `abc`, whose
//! SHA-256 is the FIPS 180-2 test vector.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use solidedge_mcp::cli::{EXIT_FAILURE, EXIT_OK, run};
use solidedge_mcp::output::Console;
use solidedge_mcp::paths::FixedEnv;
use solidedge_mcp::update::FEED_ENV;

/// SHA-256 of `abc`.
const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
/// The release the stand-in offers: always newer than the workspace version.
const NEWER: &str = "99.0.0";
const MSI: &str = "solidedge-mcp-99.0.0-x64.msi";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The stand-in: its base URL and the request heads it received.
    pub(crate) struct StandIn {
        pub(crate) base: String,
        pub(crate) heads: Arc<Mutex<Vec<String>>>,
    }

    /// Reads a request head, up to the blank line.
    fn read_head(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(1) => head.push(byte[0]),
                _ => break,
            }
        }
        String::from_utf8_lossy(&head).into_owned()
    }

    /// Serves `routes(base)` (path, body) on a fresh port until the test process ends; any
    /// other path is a 404.
    pub(crate) fn serve(routes: impl FnOnce(&str) -> Vec<(String, Vec<u8>)>) -> StandIn {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let routes = routes(&base);
        let heads = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&heads);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let head = read_head(&mut stream);
                let path = head.split_whitespace().nth(1).unwrap_or_default().to_owned();
                seen.lock().unwrap().push(head);
                let found = routes.iter().find(|(p, _)| *p == path);
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        StandIn { base, heads }
    }

    /// The routes of a newer release whose checksum file names `digest`.
    pub(crate) fn release(base: &str, digest: &str) -> Vec<(String, Vec<u8>)> {
        let json = format!(
            r#"{{"tag_name": "v{NEWER}", "draft": false, "prerelease": false, "assets": [
                {{"name": "{MSI}", "browser_download_url": "{base}/dl/{MSI}"}},
                {{"name": "{MSI}.sha256", "browser_download_url": "{base}/dl/{MSI}.sha256"}}
            ]}}"#
        );
        vec![
            ("/latest".to_owned(), json.into_bytes()),
            (format!("/dl/{MSI}"), b"abc".to_vec()),
            (format!("/dl/{MSI}.sha256"), format!("{digest}  {MSI}\n").into_bytes()),
        ]
    }

    pub(crate) struct Ran {
        pub(crate) code: u8,
        pub(crate) out: String,
        pub(crate) err: String,
    }

    /// Runs a command line with the feed at `feed` and the real system folder.
    pub(crate) fn run_line(list: &[&str], feed: &str) -> Ran {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let vars = [(FEED_ENV, feed), ("SystemRoot", system_root.as_str())];
        let args: Vec<OsString> = list.iter().map(OsString::from).collect();
        let mut console = Console::new(Vec::new(), Vec::new());
        let code = run(args, &FixedEnv(&vars), &mut console);
        let (out, err) = console.into_parts();
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        Ran { code, out: text(out), err: text(err) }
    }

    /// The folder a dry run left its package in, removed.
    pub(crate) fn remove_kept_folder(out: &str) {
        let marker = "the verified package stays in ";
        let line = out.lines().find(|l| l.contains(marker)).unwrap();
        let dir = PathBuf::from(line.split(marker).nth(1).unwrap().trim());
        assert!(dir.join(MSI).is_file(), "{}", dir.display());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

use support::*;

#[test]
fn check_reads_the_feed_with_two_headers_of_ours() {
    let stand_in = serve(|base| release(base, ABC_SHA256));
    let ran = run_line(&["update", "check"], &format!("{}/latest", stand_in.base));
    assert_eq!(ran.code, EXIT_OK, "{}", ran.err);
    assert!(ran.out.contains(&format!("latest release:  {NEWER}\n")), "{}", ran.out);
    assert!(ran.out.contains("A newer version, 99.0.0, is available."), "{}", ran.out);
    let heads = stand_in.heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 1, "a check downloads nothing: {heads:?}");
    let head = heads[0].to_ascii_lowercase();
    assert!(head.starts_with("get /latest http/1.1\r\n"), "{head}");
    let agent = format!("user-agent: solidedge-mcp/{}\r\n", env!("CARGO_PKG_VERSION"));
    assert!(head.contains(&agent), "{head}");
    assert!(head.contains("accept: application/vnd.github+json\r\n"), "{head}");
    for header in ["authorization", "cookie", "x-github-api-version"] {
        assert!(!head.contains(header), "{head}");
    }
}

#[test]
fn a_dry_run_install_downloads_verifies_and_prints_the_command() {
    let stand_in = serve(|base| release(base, ABC_SHA256));
    let feed = format!("{}/latest", stand_in.base);
    let ran = run_line(&["update", "install", "--dry-run", "--scope", "user"], &feed);
    assert_eq!(ran.code, EXIT_OK, "{}\n{}", ran.out, ran.err);
    assert!(ran.out.contains(&format!("checksum matches: {ABC_SHA256}\n")), "{}", ran.out);
    let about = ran.out.lines().find(|l| l.starts_with("about to run: ")).unwrap();
    assert!(about.contains(r"\System32\msiexec.exe"), "{about}");
    assert!(about.contains(MSI), "{about}");
    assert!(about.ends_with("/passive /norestart ALLUSERS=2 MSIINSTALLPERUSER=1"), "{about}");
    remove_kept_folder(&ran.out);
    assert_eq!(stand_in.heads.lock().unwrap().len(), 3);
}

#[test]
fn a_checksum_mismatch_over_http_deletes_the_package_and_runs_nothing() {
    let wrong = "0".repeat(64);
    let stand_in = serve(|base| release(base, &wrong));
    let feed = format!("{}/latest", stand_in.base);
    let ran = run_line(&["update", "install", "--dry-run", "--scope", "user"], &feed);
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(ran.err.contains("does not match its published checksum"), "{}", ran.err);
    assert!(ran.err.contains(&format!("download:  {ABC_SHA256}\n")), "{}", ran.err);
    assert!(!ran.out.contains("about to run"), "{}", ran.out);
}

#[test]
fn a_feed_nobody_answers_is_a_reported_failure() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let ran = run_line(&["update", "check"], &format!("http://127.0.0.1:{port}/latest"));
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(ran.err.contains("could not reach the release feed"), "{}", ran.err);
}

#[test]
fn a_feed_override_on_another_host_over_http_is_refused_without_a_request() {
    let ran = run_line(&["update", "check"], "http://mirror.example.test/latest");
    assert_eq!(ran.code, EXIT_FAILURE);
    assert!(ran.err.contains("SE_MCP_UPDATE_FEED must be an https:// address"), "{}", ran.err);
}
