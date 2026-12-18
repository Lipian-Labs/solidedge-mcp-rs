// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the permission mode lets the generic tools do (decision 13 in `docs/plan.md`).
//!
//! `se_get` and `se_release` work in every mode: a property get is a read. `se_call` runs a
//! method, and nothing in a type library says whether a method changes anything (a collection
//! lookup and a delete look alike there), so the rule is a list, not a rule derived from the
//! type information:
//!
//! - In `readonly` and `engineer` mode only the methods of [`READ_ONLY_METHODS`] are called:
//!   methods known to change nothing.
//! - In `full` mode any indexed method is called except those of [`DENIED_METHODS`]: ending
//!   Solid Edge, running macros, and saving or closing documents, which phase 3 gives tools of
//!   their own with their own rules.
//!
//! Names are compared ignoring ASCII case, as automation does.

use super::CallKind;
use super::refusal::{GenericRefusal, Rule};
use crate::mode::Mode;

/// The methods `se_call` runs in `readonly` and `engineer` mode: known to change nothing.
/// `Item` is the collection lookup.
pub const READ_ONLY_METHODS: [&str; 1] = ["Item"];

/// The methods `se_call` never runs, in any mode.
pub const DENIED_METHODS: [&str; 6] = ["Quit", "RunMacro", "Close", "Save", "SaveAs", "SaveCopyAs"];

fn listed(list: &[&str], member: &str) -> bool {
    list.iter().any(|name| name.eq_ignore_ascii_case(member))
}

/// Whether `mode` lets a generic call of `kind` reach `member`.
///
/// # Errors
///
/// [`GenericRefusal::NotAllowed`] naming the list that refused it.
pub fn check(mode: Mode, kind: CallKind, member: &str) -> Result<(), GenericRefusal> {
    let refuse = |rule| Err(GenericRefusal::NotAllowed { member: member.to_owned(), mode, rule });
    match kind {
        CallKind::Get => Ok(()),
        CallKind::Call if listed(&DENIED_METHODS, member) => refuse(Rule::DenyList),
        CallKind::Call if mode == Mode::Full || listed(&READ_ONLY_METHODS, member) => Ok(()),
        CallKind::Call => refuse(Rule::ReadOnlyList),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_decides_which_methods_se_call_runs() {
        let read_only = Err(Rule::ReadOnlyList);
        let denied = Err(Rule::DenyList);
        let cases: [(Mode, CallKind, &str, Result<(), Rule>); 12] = [
            (Mode::ReadOnly, CallKind::Get, "Documents", Ok(())),
            (Mode::ReadOnly, CallKind::Get, "Quit", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "Item", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "item", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "Add", read_only),
            (Mode::Engineer, CallKind::Call, "Item", Ok(())),
            (Mode::Engineer, CallKind::Call, "Delete", read_only),
            (Mode::Engineer, CallKind::Call, "Quit", denied),
            (Mode::Full, CallKind::Call, "Add", Ok(())),
            (Mode::Full, CallKind::Call, "Item", Ok(())),
            (Mode::Full, CallKind::Call, "saveas", denied),
            (Mode::Full, CallKind::Call, "RunMacro", denied),
        ];
        for (mode, kind, member, expected) in cases {
            let got = check(mode, kind, member).map_err(|refusal| match refusal {
                GenericRefusal::NotAllowed { rule, .. } => rule,
                other => panic!("{other:?}"),
            });
            assert_eq!(got, expected, "{mode:?} {kind:?} {member}");
        }
    }

    #[test]
    fn refusals_name_the_mode_and_how_to_change_it() {
        let text = check(Mode::ReadOnly, CallKind::Call, "Add").unwrap_err().to_string();
        assert_eq!(
            text,
            "In readonly mode se_call runs only methods known to change nothing (Item); Add is \
             not one of them. Set SE_MCP_MODE=full in the MCP client's configuration to call \
             other methods."
        );
        let text = check(Mode::Full, CallKind::Call, "Quit").unwrap_err().to_string();
        assert_eq!(
            text,
            "se_call never runs Quit, in any mode (full mode now): ending Solid Edge, running \
             macros and saving or closing documents will get tools of their own with their own \
             checks."
        );
    }
}
