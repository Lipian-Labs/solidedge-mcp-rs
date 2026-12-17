// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: attaches to the Solid Edge that is running on this machine, if any.
//!
//! `cargo test -p se-com --test automation_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and only reads: the application's `Version` and `Visible`
//! properties, its `Documents` collection and that collection's `Count`. No method is called and
//! nothing about the documents is read or printed but their number. Each read has a 10 s timeout;
//! on a timeout or a busy server the test stops at once without retrying, since the user may have
//! a dialog open. When Solid Edge is not running it says so and passes.

#![cfg(windows)]

use std::time::{Duration, Instant};

use se_com::automation::{AutomationError, Session, SessionOptions, Target, Value};

const TIMEOUT: Duration = Duration::from_secs(10);

#[test]
#[ignore = "needs a running Solid Edge; reads four properties"]
fn attach_to_the_running_solid_edge() {
    // Runs one read, prints how long it took, and stops the test on any error.
    let read = |label: &str, run: &dyn Fn() -> Result<Value, AutomationError>| {
        let started = Instant::now();
        let result = run();
        let took = started.elapsed();
        match result {
            Ok(value) => {
                println!("{label}: {} us", took.as_micros());
                value
            }
            Err(e) => {
                println!("{label}: failed after {} us: {e}", took.as_micros());
                panic!("stopping after the first failure, without retrying: {e}");
            }
        }
    };
    let session =
        Session::solid_edge(SessionOptions::default().with_call_timeout(TIMEOUT)).unwrap();
    let started = Instant::now();
    let attached = session.attach();
    let took = started.elapsed();
    match attached {
        Err(AutomationError::NotRunning { .. }) => {
            println!("Solid Edge: not running ({} us); nothing else is read", took.as_micros());
            return;
        }
        Err(e) => panic!("attach failed after {} us: {e}", took.as_micros()),
        Ok(_) => println!("Solid Edge: attached ({} us)", took.as_micros()),
    }
    let version = read("Version", &|| session.get(Target::Root, "Version", &[]));
    println!("  version: {version:?}");
    let visible = read("Visible", &|| session.get(Target::Root, "Visible", &[]));
    println!("  visible: {visible:?}");
    let documents = read("Documents", &|| session.get(Target::Root, "Documents", &[]));
    let Some(documents) = documents.as_handle() else {
        panic!("Documents is not an object: {documents:?}");
    };
    let count = read("Documents.Count", &|| session.get(documents.into(), "Count", &[]));
    println!("  documents open: {count:?}");
    assert!(matches!(count, Value::Int(n) if n >= 0));
    session.release(documents).unwrap();
}
