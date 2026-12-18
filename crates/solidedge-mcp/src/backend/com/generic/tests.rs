// SPDX-License-Identifier: MIT OR Apache-2.0
//! The generic calls against a scripted [`Automation`] double whose objects are minted handles
//! with an invented type identity each, so every handle is counted: a call releases everything
//! it does not keep, kept objects outlive the call, and nothing is sent before the checks pass.
//! Every name is invented.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{
    Access, Argument, AutomationError, ByRef, ByRefElement, ByRefKind, CallOutputs, Handle, Target,
    TypeIdentity, Value,
};

use super::super::{Automation, ItemAccess, Reader, retry_releases};
use super::{Ask, Kept, call, release};
use crate::backend::generic::refusal::{LiveReason, MemberRef, ParamRef};
use crate::backend::generic::{
    CallKind, CallPlan, GenericAnswer, GenericArg, GenericOutcome, GenericOutput, GenericRefusal,
    GenericRequest, GenericTarget, GenericValue, HandlePlace, HandleText, KeptObject,
    MAX_KEPT_HANDLES, ObjectType, OutputParam, ReleaseOutcome, ReleaseRequest, Scalar,
};
use crate::backend::{BackendError, DialogInfo};

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;

/// The invented type of each object id; ids missing here offer no type information.
const TYPES: [(&str, &str, &str); 3] = [
    ("app", "Application", "DemoLib"),
    ("docs", "Documents", "DemoLib"),
    ("doc", "PartDocument", "PartLib"),
];

/// A scripted object model.
#[derive(Default)]
struct Fake {
    live: Mutex<HashMap<Handle, &'static str>>,
    minted: Mutex<u32>,
    /// Every get and call, as "get app.Name".
    log: Mutex<Vec<String>>,
    no_active_document: bool,
    release_fails: Mutex<bool>,
    /// The arguments of every by-reference call.
    by_ref: Mutex<Vec<Vec<Argument>>>,
    /// The arguments of every plain get and call.
    plain: Mutex<Vec<Vec<Value>>>,
}

impl Fake {
    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn mint(&self, id: &'static str) -> Value {
        let mut minted = self.minted.lock().unwrap();
        *minted = minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
        self.live.lock().unwrap().insert(handle, id);
        Value::Object(handle)
    }

    fn id(&self, target: Target) -> Result<&'static str, AutomationError> {
        match target {
            Target::Root => Ok("app"),
            Target::Object(handle) => self
                .live
                .lock()
                .unwrap()
                .get(&handle)
                .copied()
                .ok_or(AutomationError::StaleHandle { handle }),
        }
    }

    fn answer(&self, kind: &str, target: Target, name: &str) -> Result<Value, AutomationError> {
        let id = self.id(target)?;
        self.log.lock().unwrap().push(format!("{kind} {id}.{name}"));
        match (kind, id, name) {
            ("get", "app", "Name") => Ok(Value::Str("Demo".to_owned())),
            ("get", "app", "Documents") => Ok(self.mint("docs")),
            ("get", "app", "ActiveDocument") if self.no_active_document => Ok(Value::Nothing),
            ("get", "app", "ActiveDocument") => Ok(self.mint("doc")),
            ("get", "app", "Bare") => Ok(self.mint("bare")),
            ("get", "app", "Children") => {
                Ok(Value::Array(vec![self.mint("doc"), self.mint("doc")]))
            }
            ("get", "docs", "Count") => Ok(Value::Int(1)),
            ("call", "docs", "Item") => Ok(self.mint("doc")),
            ("get", "doc", "Name") => Ok(Value::Str("Widget.par".to_owned())),
            _ => Err(AutomationError::MemberNotFound {
                member: name.to_owned(),
                access: if kind == "get" { Access::Get } else { Access::Call },
                hresult: DISP_E_MEMBERNOTFOUND,
            }),
        }
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.plain.lock().unwrap().push(args.to_vec());
        self.answer("get", target, name)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.plain.lock().unwrap().push(args.to_vec());
        self.answer("call", target, name)
    }

    fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        let id = self.id(target)?;
        self.log.lock().unwrap().push(format!("call_by_ref {id}.{name}"));
        self.by_ref.lock().unwrap().push(args.to_vec());
        let outputs = match name {
            "Extents" => vec![Value::Float(0.0), Value::Float(0.03)],
            "Faces" => {
                vec![Value::Array(vec![self.mint("doc"), self.mint("doc")]), Value::Nothing]
            }
            _ => {
                return Err(AutomationError::MemberNotFound {
                    member: name.to_owned(),
                    access: Access::Call,
                    hresult: DISP_E_MEMBERNOTFOUND,
                });
            }
        };
        Ok(CallOutputs { value: Value::Int(2), outputs })
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        if *self.release_fails.lock().unwrap() {
            return Err(AutomationError::Busy {
                member: "Item".to_owned(),
                running_for: Duration::from_millis(1500),
            });
        }
        match self.live.lock().unwrap().remove(&handle) {
            Some(_) => Ok(()),
            None => Err(AutomationError::StaleHandle { handle }),
        }
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }

    fn type_identity(&self, target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        let id = self.id(target)?;
        Ok(TYPES.iter().find(|(i, _, _)| *i == id).map(|(_, name, library)| TypeIdentity {
            name: (*name).to_owned(),
            library: (*library).to_owned(),
        }))
    }
}

fn request(kind: CallKind, target: GenericTarget, member: &str) -> GenericRequest {
    GenericRequest { kind, target, member: member.to_owned(), args: Vec::new() }
}

fn handle_text(slot: u32) -> HandleText {
    HandleText::parse(&format!("obj-1-1-{slot}-1")).unwrap()
}

fn object(name: &str, library: &str) -> ObjectType {
    ObjectType { name: name.to_owned(), library: library.to_owned() }
}

fn kept_object(slot: u32, name: &str, library: &str) -> GenericValue {
    GenericValue::Object(KeptObject {
        handle: handle_text(slot),
        object_type: Some(object(name, library)),
    })
}

fn pass(_: &ObjectType) -> Result<CallPlan, GenericRefusal> {
    Ok(CallPlan::default())
}

/// Runs one call with a reader that is gone when this returns; the handles left for later.
fn run_with(
    fake: &Fake,
    kept: &mut Kept,
    ask: Ask<'_>,
) -> (Result<GenericOutcome, BackendError>, Vec<Handle>) {
    let (mut leftover, mut item) = (Vec::new(), None::<ItemAccess>);
    let outcome = {
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        call(&mut reader, kept, ask)
    };
    (outcome, leftover)
}

fn run(fake: &Fake, kept: &mut Kept, asked: &GenericRequest) -> GenericOutcome {
    run_with(fake, kept, Ask { request: asked, check: &pass }).0.unwrap()
}

/// A get of `member` on the application.
fn app_get(member: &str) -> GenericRequest {
    request(CallKind::Get, GenericTarget::Application, member)
}

fn give_back(fake: &Fake, kept: &mut Kept, asked: &ReleaseRequest) -> ReleaseOutcome {
    let (mut leftover, mut item) = (Vec::new(), None::<ItemAccess>);
    let mut reader = Reader::new(fake, &mut leftover, &mut item);
    release(&mut reader, kept, asked)
}

fn app() -> ObjectType {
    object("Application", "DemoLib")
}

#[test]
fn a_plain_get_keeps_nothing() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let outcome = run(&fake, &mut kept, &app_get("Name"));
    assert_eq!(
        outcome,
        GenericOutcome::Answered(GenericAnswer {
            target_type: app(),
            value: GenericValue::Text("Demo".to_owned()),
            outputs: Vec::new(),
            kept: 0,
        })
    );
    assert_eq!(fake.live(), 0);
    assert_eq!(fake.log(), ["get app.Name"]);
}

#[test]
fn objects_are_kept_and_taken_as_targets_and_arguments() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let docs = run(&fake, &mut kept, &app_get("Documents"));
    assert_eq!(
        docs,
        GenericOutcome::Answered(GenericAnswer {
            target_type: app(),
            value: kept_object(1, "Documents", "DemoLib"),
            outputs: Vec::new(),
            kept: 1,
        })
    );
    // The reader is gone, the kept object lives on.
    assert_eq!(fake.live(), 1);
    let mut item = request(CallKind::Call, GenericTarget::Handle(handle_text(1)), "Item");
    item.args = vec![GenericArg::Scalar(Scalar::Int(1))];
    let doc = run(&fake, &mut kept, &item);
    assert_eq!(
        doc,
        GenericOutcome::Answered(GenericAnswer {
            target_type: object("Documents", "DemoLib"),
            value: kept_object(2, "PartDocument", "PartLib"),
            outputs: Vec::new(),
            kept: 2,
        })
    );
    let mut with_handle = request(CallKind::Call, GenericTarget::Handle(handle_text(1)), "Item");
    with_handle.args = vec![GenericArg::Handle(handle_text(2))];
    assert!(matches!(run(&fake, &mut kept, &with_handle), GenericOutcome::Answered(_)));
    assert_eq!(fake.live(), 3);
}

#[test]
fn an_array_of_objects_keeps_each() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let outcome = run(&fake, &mut kept, &app_get("Children"));
    let GenericOutcome::Answered(answer) = outcome else { panic!("{outcome:?}") };
    assert_eq!(
        answer.value,
        GenericValue::Array(vec![
            kept_object(1, "PartDocument", "PartLib"),
            kept_object(2, "PartDocument", "PartLib"),
        ])
    );
    assert_eq!((answer.kept, fake.live()), (2, 2));
}

#[test]
fn handles_not_kept_are_refused_before_anything_is_sent() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let target = request(CallKind::Get, GenericTarget::Handle(handle_text(9)), "Count");
    assert_eq!(
        run(&fake, &mut kept, &target),
        GenericOutcome::Refused(GenericRefusal::UnknownHandle {
            handle: handle_text(9),
            place: HandlePlace::Target,
        })
    );
    let mut argument = app_get("Name");
    argument.args = vec![GenericArg::Missing, GenericArg::Handle(handle_text(9))];
    assert_eq!(
        run(&fake, &mut kept, &argument),
        GenericOutcome::Refused(GenericRefusal::UnknownHandle {
            handle: handle_text(9),
            place: HandlePlace::Argument(1),
        })
    );
    assert!(fake.log().is_empty());
}

#[test]
fn a_released_or_vanished_handle_is_stale_and_dropped() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    run(&fake, &mut kept, &app_get("Documents"));
    let asked = ReleaseRequest::Handles(vec![handle_text(1)]);
    let released = give_back(&fake, &mut kept, &asked);
    assert_eq!(released, ReleaseOutcome::Released { released: 1, kept: 0 });
    let count = request(CallKind::Get, GenericTarget::Handle(handle_text(1)), "Count");
    let stale = GenericOutcome::Refused(GenericRefusal::StaleHandle { handle: handle_text(1) });
    assert_eq!(run(&fake, &mut kept, &count), stale);
    // An object the session no longer has (its document closed, say) is dropped too.
    run(&fake, &mut kept, &app_get("Documents"));
    fake.live.lock().unwrap().clear();
    let count = request(CallKind::Get, GenericTarget::Handle(handle_text(2)), "Count");
    let stale = GenericOutcome::Refused(GenericRefusal::StaleHandle { handle: handle_text(2) });
    assert_eq!(run(&fake, &mut kept, &count), stale);
    assert_eq!(kept.len(), 0);
}

#[test]
fn the_check_runs_on_the_live_type_before_anything_is_sent() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let refused = GenericRefusal::NoActiveDocument;
    let seen = Mutex::new(Vec::new());
    let check = |t: &ObjectType| {
        seen.lock().unwrap().push(t.clone());
        Err(refused.clone())
    };
    let asked = request(CallKind::Get, GenericTarget::ActiveDocument, "Name");
    let (outcome, _) = run_with(&fake, &mut kept, Ask { request: &asked, check: &check });
    assert_eq!(outcome.unwrap(), GenericOutcome::Refused(refused.clone()));
    assert_eq!(*seen.lock().unwrap(), [object("PartDocument", "PartLib")]);
    // Only the active document was read, and it was released.
    assert_eq!(fake.log(), ["get app.ActiveDocument"]);
    assert_eq!(fake.live(), 0);
}

#[test]
fn targets_that_cannot_be_checked_or_named_are_refused() {
    let fake = Fake { no_active_document: true, ..Fake::default() };
    let mut kept = Kept::default();
    let asked = request(CallKind::Get, GenericTarget::ActiveDocument, "Name");
    let outcome = run(&fake, &mut kept, &asked);
    assert_eq!(outcome, GenericOutcome::Refused(GenericRefusal::NoActiveDocument));
    run(&fake, &mut kept, &app_get("Bare"));
    let bare = GenericTarget::Handle(handle_text(1));
    let asked = request(CallKind::Get, bare.clone(), "Name");
    assert_eq!(
        run(&fake, &mut kept, &asked),
        GenericOutcome::Refused(GenericRefusal::Unchecked { target: bare })
    );
}

#[test]
fn a_refusal_of_solid_edge_is_told_apart_from_a_failure() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let asked = request(CallKind::Call, GenericTarget::Application, "Refresh");
    assert_eq!(
        run(&fake, &mut kept, &asked),
        GenericOutcome::Refused(GenericRefusal::LiveRefused {
            at: MemberRef { object: app(), member: "Refresh".to_owned() },
            reason: LiveReason::MemberNotFound,
            argument: None,
        })
    );
}

#[test]
fn an_answer_past_the_cap_is_given_back_whole() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let filler: Vec<Handle> = (0..MAX_KEPT_HANDLES - 1)
        .map(|i| format!("obj-1-1-{}-1", i.wrapping_add(100)).parse().unwrap())
        .collect();
    filler.iter().for_each(|h| kept.add(*h));
    let outcome = run(&fake, &mut kept, &app_get("Children"));
    assert_eq!(
        outcome,
        GenericOutcome::Refused(GenericRefusal::CapReached { kept: MAX_KEPT_HANDLES - 1, more: 2 })
    );
    assert_eq!(fake.live(), 0, "both objects were released");
    assert_eq!(kept.len(), MAX_KEPT_HANDLES - 1);
}

#[test]
fn release_gives_back_what_is_kept_and_nothing_else() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    run(&fake, &mut kept, &app_get("Documents"));
    run(&fake, &mut kept, &app_get("Documents"));
    let unknown = ReleaseRequest::Handles(vec![handle_text(1), handle_text(7)]);
    assert_eq!(
        give_back(&fake, &mut kept, &unknown),
        ReleaseOutcome::Refused(GenericRefusal::UnknownHandle {
            handle: handle_text(7),
            place: HandlePlace::Release,
        })
    );
    assert_eq!((fake.live(), kept.len()), (2, 2), "nothing was released");
    assert_eq!(
        give_back(&fake, &mut kept, &ReleaseRequest::All),
        ReleaseOutcome::Released { released: 2, kept: 0 }
    );
    assert_eq!(fake.live(), 0);
}

#[test]
fn the_leftover_retry_never_touches_kept_handles() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    *fake.release_fails.lock().unwrap() = true;
    // The active document cannot be released while the worker is busy: it is left over. The
    // kept object is not.
    let asked = request(CallKind::Get, GenericTarget::ActiveDocument, "Name");
    let (outcome, mut leftover) = run_with(&fake, &mut kept, Ask { request: &asked, check: &pass });
    assert!(matches!(outcome, Ok(GenericOutcome::Answered(_))));
    let documents = app_get("Documents");
    let (_, kept_leftover) = run_with(&fake, &mut kept, Ask { request: &documents, check: &pass });
    assert!(kept_leftover.is_empty(), "{kept_leftover:?}");
    assert_eq!(leftover.len(), 1);
    *fake.release_fails.lock().unwrap() = false;
    retry_releases(&fake, &mut leftover);
    assert!(leftover.is_empty());
    assert_eq!((fake.live(), kept.len()), (1, 1), "the kept object lives on");
}

/// The plan of `members`: (position, name, element, array).
fn plan(members: &[(usize, &str, ByRefElement, bool)]) -> CallPlan {
    let outputs = members.iter().map(|(position, name, element, array)| OutputParam {
        position: *position,
        name: (*name).to_owned(),
        kind: ByRefKind { element: *element, array: *array },
    });
    CallPlan { outputs: outputs.collect(), ..CallPlan::default() }
}

/// A call of `member` on the application with `args`, checked by a check that answers
/// `planned`.
fn run_planned(
    fake: &Fake,
    kept: &mut Kept,
    (member, args, planned): (&str, Vec<GenericArg>, &CallPlan),
) -> GenericOutcome {
    let mut asked = request(CallKind::Call, GenericTarget::Application, member);
    asked.args = args;
    let check = |_: &ObjectType| Ok(planned.clone());
    run_with(fake, kept, Ask { request: &asked, check: &check }).0.unwrap()
}

fn byref(element: ByRefElement, array: bool, start: Option<Value>) -> Argument {
    Argument::ByRef(ByRef { kind: ByRefKind { element, array }, start })
}

#[test]
fn outputs_are_sent_by_reference_and_named_in_the_answer() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let min = (0, "Low", ByRefElement::F64, false);
    let planned = plan(&[min, (1, "High", ByRefElement::F64, false)]);
    let args = vec![GenericArg::Out, GenericArg::Out];
    let outcome = run_planned(&fake, &mut kept, ("Extents", args, &planned));
    let GenericOutcome::Answered(answer) = outcome else { panic!("{outcome:?}") };
    assert_eq!(answer.value, GenericValue::Int(2));
    let output = |position, name: &str, value| GenericOutput {
        position,
        name: name.to_owned(),
        value: GenericValue::Number(value),
    };
    assert_eq!(answer.outputs, [output(0, "Low", 0.0), output(1, "High", 0.03)]);
    let sent = fake.by_ref.lock().unwrap().clone();
    let out = byref(ByRefElement::F64, false, None);
    assert_eq!(sent, [vec![out.clone(), out]]);
    assert_eq!(fake.log(), ["call_by_ref app.Extents"]);
}

#[test]
fn start_values_and_left_out_outputs_are_sent_as_given() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let planned = plan(&[(0, "Params", ByRefElement::F64, true)]);
    let start = GenericArg::Array(vec![Scalar::Number(0.5), Scalar::Int(1)]);
    let args = vec![start, GenericArg::Missing];
    let outcome = run_planned(&fake, &mut kept, ("Extents", args, &planned));
    assert!(matches!(outcome, GenericOutcome::Answered(_)), "{outcome:?}");
    let sent = fake.by_ref.lock().unwrap().clone();
    let start = Value::Array(vec![Value::Float(0.5), Value::Int(1)]);
    let params = byref(ByRefElement::F64, true, Some(start));
    assert_eq!(sent, [vec![params, Argument::Value(Value::MISSING)]]);
}

#[test]
fn object_outputs_are_kept_and_a_null_one_is_nothing() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let faces = (0, "Faces", ByRefElement::Object, true);
    let planned = plan(&[faces, (1, "Owner", ByRefElement::Object, false)]);
    let outcome = run_planned(&fake, &mut kept, ("Faces", vec![GenericArg::Out; 2], &planned));
    let GenericOutcome::Answered(answer) = outcome else { panic!("{outcome:?}") };
    let faces = GenericValue::Array(vec![
        kept_object(1, "PartDocument", "PartLib"),
        kept_object(2, "PartDocument", "PartLib"),
    ]);
    let values: Vec<&GenericValue> = answer.outputs.iter().map(|o| &o.value).collect();
    assert_eq!(values, [&faces, &GenericValue::Nothing]);
    assert_eq!((answer.kept, fake.live(), kept.len()), (2, 2, 2));
}

#[test]
fn output_objects_past_the_cap_are_given_back_whole() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let filler: Vec<Handle> = (0..MAX_KEPT_HANDLES - 1)
        .map(|i| format!("obj-1-1-{}-1", i.wrapping_add(100)).parse().unwrap())
        .collect();
    filler.iter().for_each(|h| kept.add(*h));
    let planned = plan(&[(0, "Faces", ByRefElement::Object, true)]);
    let outcome = run_planned(&fake, &mut kept, ("Faces", vec![GenericArg::Out], &planned));
    assert_eq!(
        outcome,
        GenericOutcome::Refused(GenericRefusal::CapReached { kept: MAX_KEPT_HANDLES - 1, more: 2 })
    );
    assert_eq!(fake.live(), 0, "both objects were released");
}

#[test]
fn an_out_marker_the_plan_does_not_send_is_refused_before_anything_is_sent() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let none = CallPlan::default();
    let outcome = run_planned(&fake, &mut kept, ("Extents", vec![GenericArg::Out], &none));
    assert_eq!(
        outcome,
        GenericOutcome::Refused(GenericRefusal::NotAnOutput {
            at: Box::new(MemberRef { object: app(), member: "Extents".to_owned() }),
            param: ParamRef { position: 0, name: String::new() },
        })
    );
    assert!(fake.log().is_empty());
}

mod inputs;
