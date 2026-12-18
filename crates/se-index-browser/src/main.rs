// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se-index-browser`: a development-only window for browsing the Solid Edge API index the MCP
//! server answers from.
//!
//! `se-index-browser [--index <file>]` opens the index the server would use (`--index`, else
//! `SE_MCP_INDEX`, else the per-user default) read-only and shows its types in a table that a
//! search box narrows as you type; choosing a type lists its members with their signatures,
//! and choosing a member lists its parameters. Without an index the window says where it
//! looked and names `solidedge-mcp index build`.
//!
//! This program is not part of the server, the installer or a release. See `README.md`.

mod catalog;
mod cli;
#[cfg(test)]
mod scratch;
mod source;
mod ui;

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use se_index::db::Index;

use crate::cli::{Command, USAGE};
use crate::ui::{Browser, Notice};

/// The window's width when it opens, in logical pixels.
const WINDOW_WIDTH: f32 = 1500.0;
/// The window's height when it opens, in logical pixels.
const WINDOW_HEIGHT: f32 = 900.0;
/// The exit code for a command line that cannot be read.
const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    match cli::parse(std::env::args_os().skip(1)) {
        Ok(Command::Browse { index }) => {
            run_window(source::open(index.as_deref(), |key| std::env::var_os(key)));
            ExitCode::SUCCESS
        }
        Ok(Command::Help) => {
            // If standard output cannot be written, there is nobody to tell.
            let _unwritten = writeln!(std::io::stdout().lock(), "{USAGE}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            // If standard error cannot be written either, the exit code still tells.
            let _unwritten = writeln!(std::io::stderr().lock(), "se-index-browser: {error}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

/// Opens the application and its one window, on the index or on the reason there is none, and
/// returns when the window is closed.
fn run_window(opened: Result<Index, String>) {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx: &mut App| {
        gpui_kit::init(cx);
        cx.on_window_closed(|cx, _closed| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = window_options(opened.as_ref().ok().map(Index::path), cx);
        match opened {
            Ok(index) => gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| Browser::new(index, window, cx))
            })
            .detach_and_log_err(cx),
            Err(message) => {
                gpui_kit::open_window(options, cx, move |_, cx| cx.new(|_| Notice::new(&message)))
                    .detach_and_log_err(cx);
            }
        }
    });
}

/// A window of the opening size, centred on the main display, titled with the index file.
fn window_options(index: Option<&Path>, cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
    let title = match index {
        Some(path) => format!("Solid Edge API index: {}", path.display()),
        None => "Solid Edge API index".to_owned(),
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..TitlebarOptions::default() }),
        ..WindowOptions::default()
    }
}
