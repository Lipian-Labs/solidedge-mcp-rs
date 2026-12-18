// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `se_status` line, reasons inside sentences, and a long refused value.

use std::time::Duration;

use serde_json::json;

use super::*;

fn busy() -> BackendError {
    BackendError::Busy { detail: "an invented call".to_owned() }
}

#[test]
fn the_status_line_says_on_off_or_unknown_with_the_reason() {
    assert_eq!(status_line(&Ok(Some(true)), false), "on");
    assert_eq!(status_line(&Ok(Some(true)), true), "on", "a read showing on owes nothing");
    assert_eq!(status_line(&Ok(Some(false)), false), "off (a write call turns them back on)");
    assert_eq!(status_line(&Ok(None), false), "unknown (not attached to Solid Edge)");
    assert_eq!(
        status_line(&Err(busy()), false),
        "unknown (Solid Edge is busy (an invented call))"
    );
    assert_eq!(
        status_line(&Err(busy()), true),
        "unknown (Solid Edge is busy (an invented call)); a restore failed earlier, so the next \
         write call turns them on"
    );
}

#[test]
fn a_reason_is_the_error_without_its_full_stop() {
    let timeout = BackendError::Timeout {
        what: "Application.DisplayAlerts".to_owned(),
        waited: Duration::from_millis(250),
    };
    assert_eq!(
        reason(&timeout),
        "Solid Edge did not answer Application.DisplayAlerts within 250 ms (SE_MCP_TIMEOUT_MS)"
    );
    assert_eq!(
        not_restored(&reason(&busy())),
        "DisplayAlerts could not be turned back on (Solid Edge is busy (an invented call)); the \
         next write call turns it on."
    );
}

#[test]
fn only_a_missing_solid_edge_counts_as_gone() {
    assert!(is_gone(&BackendError::NotRunning { detail: "invented".to_owned() }));
    assert!(is_gone(&BackendError::Disconnected { detail: "invented".to_owned() }));
    assert!(!is_gone(&busy()));
}

#[test]
fn a_long_refused_value_is_cut() {
    let long = "x".repeat(100);
    let text = bad_value(&json!(long));
    let shown: String = format!("\"{long}").chars().take(MAX_SHOWN_CHARS).collect();
    assert_eq!(text, format!("`alerts` must be \"on\" or \"off\", not {shown}; nothing was sent."));
}
