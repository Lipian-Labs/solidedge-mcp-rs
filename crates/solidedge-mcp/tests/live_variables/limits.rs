// SPDX-License-Identifier: MIT OR Apache-2.0
//! The limit of `se_variable_set` end to end through rmcp's client, against the stand-in of
//! `live_variables.rs`: the dry run, the refused combinations (nothing is sent), the request as
//! checked data, and the texts of the limit read back and of a value outside a limit. Every
//! name is invented; expected text is written by hand.

use solidedge_mcp::backend::variable_set::limits::{End, Limit, Range};
use solidedge_mcp::backend::variable_set::{LimitAsk, LimitBlock, LimitDone, LimitPut, LimitState};

use super::*;

/// 1 in to 3 in, both ends allowed.
fn one_to_three() -> Limit {
    let end = |value| End { value, exclusive: false };
    Limit::Range(Range::Both(end(IN), end(3.0 * IN)))
}

#[tokio::test]
async fn limit_dry_runs_and_refused_combinations_send_nothing() {
    let backend = seeded();
    let client = connect("limits-dry", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let dry = ok(
        &client,
        "se_variable_set",
        json!({"document": "doc-1", "name": "Width", "min": 1, "max": 3, "units": "in",
               "dry_run": true}),
    )
    .await;
    for part in [
        "Dry run: Width in doc-1 would keep its value and formula",
        "Then the range 1 in to 3 in (both allowed) would be set as its limit",
        "Nothing was sent to Solid Edge and nothing changed.",
    ] {
        assert!(dry.contains(part), "{part}: {dry}");
    }
    let cases = [
        (json!({"document": "doc-1", "name": "Width", "min": 1}), "need `units`"),
        (
            json!({"document": "doc-1", "name": "Width", "min": 3, "max": 1, "units": "in"}),
            "`min` (3 in) must be below `max` (1 in)",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "allowed": [1, 2], "clear_limit": true,
                   "units": "in"}),
            "Give one limit",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "value": 2, "units": "in", "min": 3,
                   "max": 4}),
            "does not hold the value 2 in",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "min": 1, "max_exclusive": true,
                   "units": "in"}),
            "`max_exclusive` goes with `max`",
        ),
    ];
    for (args, expected) in cases {
        let text = err(&client, "se_variable_set", args).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_limit_arrives_as_checked_data_and_is_reported_from_the_read_back() {
    let backend = seeded();
    let client = connect("limits-put", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let done = LimitDone {
        put: Some(LimitPut::Sent { refused: None }),
        after: LimitState::Limited(one_to_three()),
        cleared_first: false,
    };
    backend.0.lock().unwrap().outcome = Ok(SetResult { limit: Some(done), ..edited() });
    let args = json!({"document": "doc-1", "name": "Width", "value": 3, "units": "in", "min": 1,
                      "max": 3});
    let text = ok(&client, "se_variable_set", args).await;
    for part in [
        "Edited Width in doc-1 with the value 3 in.\n",
        "Limit: 1 in to 3 in (both allowed).",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    {
        let s = backend.0.lock().unwrap();
        let asked = LimitAsk::Put { limit: one_to_three(), units: ValueUnits::Inch };
        assert_eq!(s.sets[0].limit, Some(asked));
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_value_outside_the_limit_is_an_error_result() {
    let backend = seeded();
    let client = connect("limits-err", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let outside = LimitBlock::Outside { value: 4.0 * IN, limit: one_to_three() };
    backend.0.lock().unwrap().outcome = Err(VariableRefusal::Limit(outside));
    let args = json!({"document": "doc-1", "name": "Width", "value": 4, "units": "in"});
    let text = err(&client, "se_variable_set", args).await;
    let expected = "Refused: 4 in is outside the limit of Width, the range 1 in to 3 in (both \
                    allowed), and Solid Edge would keep the old value with no error.";
    assert!(text.contains(expected), "{text}");
    client.cancel().await.unwrap();
}
