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
//! - In `full` mode any indexed method is called except those [`denied`] matches, in every
//!   mode and on every type: document and application lifecycle (names starting with `Save`,
//!   `Close`, `Quit`, `Exit` or `Open`, which phase 3 gives tools of their own with their own
//!   rules), writing files or printing (names starting with `Export` or `Print`), application
//!   settings (`SetGlobalParameter`), anything that runs code or a user-interface command
//!   (names starting with `Run` or `StartCommand`, or containing `Macro`), and file dialogs
//!   (names starting with `GetOpenFileName`, `GetSaveAsFileName` or `GetTemplateFileName`; by
//!   name, not measured: a dialog would stop every later call until a person closes it).
//!
//! A deny rule by name cannot be complete: a method with a harmless name may still write a
//! file. `full` mode is the user's choice to let the client model, and the rule removes what
//! is known to reach outside the model.
//!
//! The rule is checked against the member name as the API index resolved it, not the text the
//! client typed. Names are compared ignoring ASCII case, as automation does.
//!
//! # `se_set`
//!
//! `se_set` is offered in `full` mode only (the server removes it otherwise). In every mode it
//! never writes ([`check_set`]) a property of the application object itself (a target whose
//! live type is [`APPLICATION_TYPE`]: alerts, visibility, interactivity, screen updating and
//! the other application settings stay as the user set them), nor the names of
//! [`SET_DENIED_NAMES`] on any object (`Dirty` and `ReadOnly` guard `se_save` and `se_close`;
//! alerts are left to the user).

use super::refusal::{GenericRefusal, MemberRef, Rule};
use super::set::{SetDenial, SetRefusal};
use super::{CallKind, ObjectType};
use crate::mode::Mode;

/// The methods `se_call` runs in `readonly` and `engineer` mode: known to change nothing.
/// `Item` is the collection lookup.
pub const READ_ONLY_METHODS: [&str; 1] = ["Item"];

/// Name starts `se_call` never runs: lifecycle (`Save`, `Close`, `Quit`, `Exit`, `Open`),
/// writing files and printing (`Export`, `Print`), running code or commands (`Run`,
/// `StartCommand`) and file dialogs (`GetOpenFileName`, `GetSaveAsFileName`,
/// `GetTemplateFileName`).
pub const DENIED_PREFIXES: [&str; 12] = [
    "Save",
    "Close",
    "Quit",
    "Exit",
    "Open",
    "Export",
    "Print",
    "Run",
    "StartCommand",
    "GetOpenFileName",
    "GetSaveAsFileName",
    "GetTemplateFileName",
];

/// Name parts `se_call` never runs: anything about macros.
pub const DENIED_CONTAINS: [&str; 1] = ["Macro"];

/// Whole names `se_call` never runs: changing an application setting.
pub const DENIED_NAMES: [&str; 1] = ["SetGlobalParameter"];

/// The live type name of the application object, whose properties `se_set` never writes.
pub const APPLICATION_TYPE: &str = "Application";

/// Property names `se_set` never writes, on any object.
pub const SET_DENIED_NAMES: [&str; 3] = ["Dirty", "ReadOnly", "DisplayAlerts"];

/// Whether `name` starts with `prefix`, ignoring ASCII case.
fn starts_with(name: &str, prefix: &str) -> bool {
    name.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Whether `se_call` never runs a method named `name`, in any mode.
///
/// The rule is coarse on purpose: any name starting with `Open` is denied, so a harmless
/// method named like `OpeningCount` is refused too; a false refusal is cheaper than a method
/// that opens, saves, closes or runs something.
#[must_use]
pub fn denied(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    DENIED_PREFIXES.iter().any(|prefix| starts_with(name, prefix))
        || DENIED_CONTAINS.iter().any(|part| lower.contains(&part.to_ascii_lowercase()))
        || DENIED_NAMES.iter().any(|whole| whole.eq_ignore_ascii_case(name))
}

/// Whether `mode` lets a generic call of `kind` reach `member`, the name as the index
/// resolved it.
///
/// # Errors
///
/// [`GenericRefusal::NotAllowed`] naming the rule that refused it.
pub fn check(mode: Mode, kind: CallKind, member: &str) -> Result<(), GenericRefusal> {
    let refuse = |rule| Err(GenericRefusal::NotAllowed { member: member.to_owned(), mode, rule });
    let allowed = READ_ONLY_METHODS.iter().any(|name| name.eq_ignore_ascii_case(member));
    match kind {
        // `se_set`'s rule needs the target's type: `check_set`.
        CallKind::Get | CallKind::Set => Ok(()),
        CallKind::Call if denied(member) => refuse(Rule::DenyList),
        CallKind::Call if mode == Mode::Full || allowed => Ok(()),
        CallKind::Call => refuse(Rule::ReadOnlyList),
    }
}

/// Why `se_set` never writes `member` (the name as the index resolved it) on an object of live
/// type `object`, in any mode; `None` when the rule lets it through.
#[must_use]
pub fn set_denied(object: &ObjectType, member: &str) -> Option<SetDenial> {
    if object.name.eq_ignore_ascii_case(APPLICATION_TYPE) {
        return Some(SetDenial::Application);
    }
    SET_DENIED_NAMES.iter().any(|name| name.eq_ignore_ascii_case(member)).then_some(SetDenial::Name)
}

/// Whether the deny rule of `se_set` lets it write `member` on an object of live type `object`.
///
/// # Errors
///
/// [`SetRefusal::Denied`] naming the part of the rule that refused it.
pub fn check_set(object: &ObjectType, member: &str) -> Result<(), GenericRefusal> {
    match set_denied(object, member) {
        Some(why) => {
            let at = MemberRef { object: object.clone(), member: member.to_owned() };
            Err(SetRefusal::Denied { at, why }.into())
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(name: &str) -> ObjectType {
        ObjectType { name: name.to_owned(), library: "DemoLib".to_owned() }
    }

    #[test]
    fn se_set_never_writes_the_application_or_the_denied_names() {
        let (app, doc) = (object("Application"), object("WidgetDocument"));
        let cases = [
            (&app, "Visible", Some(SetDenial::Application)),
            (&app, "DisplayAlerts", Some(SetDenial::Application)),
            (&object("application"), "Caption", Some(SetDenial::Application)),
            (&doc, "Dirty", Some(SetDenial::Name)),
            (&doc, "readonly", Some(SetDenial::Name)),
            (&doc, "DisplayAlerts", Some(SetDenial::Name)),
            (&doc, "Name", None),
            (&doc, "DirtyCount", None),
            (&object("ApplicationEvents"), "Visible", None),
        ];
        for (object, member, expected) in cases {
            assert_eq!(set_denied(object, member), expected, "{} {member}", object.name);
        }
        assert_eq!(check_set(&doc, "Ratio"), Ok(()));
    }

    #[test]
    fn se_set_refusals_say_what_is_never_written_and_why() {
        let text = check_set(&object("Application"), "Visible").unwrap_err().to_string();
        assert_eq!(
            text,
            "se_set never writes Visible of Application (library DemoLib): the application's \
             settings (alerts, visibility, interactivity, screen updating and the rest) stay as \
             the user set them, in every mode. Nothing was sent."
        );
        let text = check_set(&object("WidgetDocument"), "Dirty").unwrap_err().to_string();
        assert_eq!(
            text,
            "se_set never writes Dirty of WidgetDocument (library DemoLib): Dirty, ReadOnly and \
             DisplayAlerts are never written on any object, in any mode (se_save and se_close \
             rely on the first two, and alerts are left to the user). Nothing was sent."
        );
    }

    #[test]
    fn the_deny_rule_matches_lifecycle_and_code_running_names() {
        let cases = [
            ("Quit", true),
            ("RunMacro", true),
            ("runmacro", true),
            ("Close", true),
            ("Save", true),
            ("SaveAs", true),
            ("SaveCopyAs", true),
            ("SaveAsJT", true),
            ("CloseDocument", true),
            ("Open", true),
            ("OpenInBackground", true),
            ("StartCommand", true),
            ("startcommand", true),
            ("ExecuteMacroFile", true),
            ("Item", false),
            ("Add", false),
            ("AddFiniteExtrudedProtrusion", false),
            ("Delete", false),
            ("Activate", false),
            ("StartCommandLater", true),
            ("ExportToFile", true),
            ("PrintOut", true),
            ("Exit", true),
            ("SetGlobalParameter", true),
            ("GetGlobalParameter", false),
            ("Sa", false),
            ("GetOpenFileName", true),
            ("GetOpenFileNameEx", true),
            ("getsaveasfilename", true),
            ("GetTemplateFileName", true),
            ("GetFileName", false),
            ("GetParamExtents", false),
        ];
        for (name, expected) in cases {
            assert_eq!(denied(name), expected, "{name}");
        }
    }

    #[test]
    fn the_mode_decides_which_methods_se_call_runs() {
        let read_only = Err(Rule::ReadOnlyList);
        let denied = Err(Rule::DenyList);
        let cases: [(Mode, CallKind, &str, Result<(), Rule>); 13] = [
            (Mode::ReadOnly, CallKind::Get, "Documents", Ok(())),
            (Mode::ReadOnly, CallKind::Get, "OpenDocuments", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "Item", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "item", Ok(())),
            (Mode::ReadOnly, CallKind::Call, "Add", read_only),
            (Mode::Engineer, CallKind::Call, "Item", Ok(())),
            (Mode::Engineer, CallKind::Call, "Delete", read_only),
            (Mode::Engineer, CallKind::Call, "Quit", denied),
            (Mode::Full, CallKind::Call, "Add", Ok(())),
            (Mode::Full, CallKind::Call, "Item", Ok(())),
            (Mode::Full, CallKind::Call, "SaveAsJT", denied),
            (Mode::Full, CallKind::Call, "RunMacro", denied),
            (Mode::Full, CallKind::Call, "StartCommand", denied),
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
        let text = check(Mode::Full, CallKind::Call, "SaveAsJT").unwrap_err().to_string();
        assert_eq!(
            text,
            "se_call never runs SaveAsJT, and no mode allows it (full mode now). It does not open, \
             save, close, export or print documents, show file dialogs, end Solid Edge, change \
             application settings, or run macros or commands. Use se_open, se_save, se_close and \
             se_export for documents."
        );
    }
}
