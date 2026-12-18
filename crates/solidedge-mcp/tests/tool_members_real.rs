// SPDX-License-Identifier: MIT OR Apache-2.0
//! Runs the tool members report on the real index of this machine (`SE_MCP_INDEX`, else the
//! per-user default) and checks that every manifest names only types and members the index has,
//! and that each type's counts fit in its members. Ignored by default: the index is built from
//! Siemens-owned type libraries and is never part of the repository. Only the manifests' own
//! names and the counts are printed.
//!
//! ```powershell
//! cargo test --release -p solidedge-mcp --test tool_members_real -- --ignored --nocapture
//! ```

use se_index::db::Index;
use solidedge_mcp::paths::{self, ProcessEnv};
use solidedge_mcp::tool_members::{self, TOOLS};

#[test]
#[ignore = "reads the real index of this machine"]
fn the_manifests_name_only_types_and_members_the_real_index_has() {
    let (path, _) = paths::index_path(None, &ProcessEnv).unwrap();
    if !path.is_file() {
        println!("no index at the default path; nothing to check");
        return;
    }
    let scan = tool_members::scan(&Index::open(&path).unwrap(), TOOLS).unwrap();
    let problems: Vec<String> = scan.problems.iter().map(ToString::to_string).collect();
    assert!(problems.is_empty(), "{problems:#?}");
    for tool in &scan.tools {
        for counts in &tool.types {
            let parts =
                [counts.used, counts.offered, counts.not_applicable, counts.missing.len()];
            assert_eq!(parts.iter().sum::<usize>(), counts.members, "{}", counts.type_name);
            println!(
                "{} {}: {} members, {} used, {} offered, {} not applicable, {} missing",
                tool.tool,
                counts.type_name,
                counts.members,
                counts.used,
                counts.offered,
                counts.not_applicable,
                counts.missing.len()
            );
        }
    }
}
