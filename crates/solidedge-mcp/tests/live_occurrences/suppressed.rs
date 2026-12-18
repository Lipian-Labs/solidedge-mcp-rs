// SPDX-License-Identifier: MIT OR Apache-2.0
//! Suppressed top-level occurrences, end to end against the stand-in: `se_occurrences` lists
//! them in a section of their own after the rows, `se_bom` counts them as left out, and a read
//! Solid Edge refused is one line in both. Every name is invented; expected text is written by
//! hand.

use std::sync::Arc;

use serde_json::json;
use solidedge_mcp::backend::{Backend, Suppressed, SuppressedComponent};
use solidedge_mcp::mode::Mode;

use super::support::*;

fn hidden(name: &str, id: i64, file: &str) -> SuppressedComponent {
    SuppressedComponent { name: Some(name.to_owned()), id: Some(id), file: Some(file.to_owned()) }
}

/// The stand-in with Frame.asm's suppressed occurrences set to `suppressed`.
fn frame_with(suppressed: Suppressed) -> Arc<dyn Backend> {
    let backend = solid_edge();
    backend.0.lock().unwrap().docs[0].suppressed = suppressed;
    backend
}

fn two() -> Suppressed {
    Suppressed::Read {
        count: 2,
        components: vec![
            hidden("Bolt.par:2", 4, "C:\\Lib\\Bolt.par"),
            hidden("Lid.par:1", 5, "D:\\Old\\Lid.par"),
        ],
        capped: false,
    }
}

#[tokio::test]
async fn suppressed_occurrences_are_listed_after_the_tree_and_left_out_of_the_bom() {
    let client = connect("suppressed", Mode::ReadOnly, frame_with(two())).await;
    assert_eq!(
        ok(&client, "se_occurrences", json!({})).await,
        "Occurrences of \"Frame.asm\" (assembly), top level only: 3 at the top level.\n\
         - 1 \"Base.par:1\", file \"Base.par\"\n\
         - 2 \"Hinge.asm:1\", file \"Hinge.asm\", assembly of 2 sub-occurrences\n\
         - 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4\n\
         Suppressed (not in the list above): 2\n\
         - \"Bolt.par:2\", file \"Bolt.par\"\n\
         - \"Lid.par:1\", file \"Lid.par\"\n\
         Read 3 occurrences in 12.0 ms (32 calls to Solid Edge).\n"
    );
    let text = ok(&client, "se_occurrences", json!({"paths": true})).await;
    assert!(text.contains("\n- \"Lid.par:1\", file \"D:\\Old\\Lid.par\"\n"), "{text}");
    let text = ok(&client, "se_occurrences", json!({"limit": 1})).await;
    assert!(
        text.contains(
            "Suppressed (not in the list above): 2\n\
             - \"Bolt.par:2\", file \"Bolt.par\"\n\
             - and 1 more not read (`limit`)\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_bom", json!({"levels": "top"})).await;
    assert!(text.contains("\nLeft out: 2 suppressed (se_occurrences names them).\n"), "{text}");
    assert!(!text.contains("Lid.par"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_refused_read_of_the_suppressed_occurrences_is_one_line() {
    let refused = Suppressed::Unknown {
        reason: "Solid Edge refused GetSuppressedComponents: no such member".to_owned(),
    };
    let client = connect("suppressed-refused", Mode::ReadOnly, frame_with(refused)).await;
    let text = ok(&client, "se_occurrences", json!({})).await;
    assert!(
        text.ends_with(
            "- 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4\n\
             Suppressed occurrences could not be read (Solid Edge refused \
             GetSuppressedComponents: no such member).\n\
             Read 3 occurrences in 12.0 ms (32 calls to Solid Edge).\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_bom", json!({})).await;
    assert!(
        text.contains(
            "\nSuppressed occurrences could not be counted (Solid Edge refused \
             GetSuppressedComponents: no such member).\n"
        ),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn none_suppressed_changes_nothing() {
    let client = connect("suppressed-none", Mode::ReadOnly, solid_edge()).await;
    let tree = ok(&client, "se_occurrences", json!({"depth": 2})).await;
    let bom = ok(&client, "se_bom", json!({})).await;
    assert!(!tree.contains("uppressed") && !bom.contains("uppressed"), "{tree}{bom}");
    client.cancel().await.unwrap();
}
