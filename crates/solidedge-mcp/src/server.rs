// SPDX-License-Identifier: MIT OR Apache-2.0
//! The MCP server (work in progress).

use std::path::PathBuf;

/// Run the MCP server on stdin/stdout until the client disconnects.
///
/// # Errors
///
/// A message when the server cannot start.
pub fn serve_stdio(_index: PathBuf, _build_command: String) -> Result<(), String> {
    Err("serve is not implemented yet".to_owned())
}
