// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_set` against a scripted [`Automation`] double holding a few invented properties of the
//! root object: a put that reads back equal, one Solid Edge ignores, one it refuses with an
//! exception, one that cannot be read, an object property, and a dry run. Every handle is
//! counted: objects read back are never kept. Every name is invented.

use std::collections::HashMap;
use std::sync::Mutex;

use se_com::automation::{Access, AutomationError, Handle, Target, TypeIdentity, Value};

use super::super::super::{Automation, ItemAccess, Reader};
use super::{Kept, SetAsk, set};
use crate::backend::generic::refusal::{LiveReason, MemberRef};
use crate::backend::generic::{
    GenericArg, GenericRefusal, GenericTarget, GenericValue, HandlePlace, HandleText, ObjectType,
    Reading, Scalar, SetAnswer, SetOutcome, SetPlan, SetRequest,
};
use crate::backend::{BackendError, DialogInfo};

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;
/// The error code the double's exceptions carry.
const REFUSED_CODE: u16 = 1001;

/// A scripted root object `Gear` with properties, and minted `Spoke` objects.
#[derive(Default)]
struct Fake {
    /// The root's plain properties.
    values: Mutex<HashMap<String, Value>>,
    /// Live minted objects.
    live: Mutex<Vec<Handle>>,
    minted: Mutex<u32>,
    /// Every get and put, as "get Ratio" or "put Ratio = Float(3.0)".
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn with(values: &[(&str, Value)]) -> Self {
        let fake = Self::default();
        let map = values.iter().map(|(name, value)| ((*name).to_owned(), value.clone()));
        *fake.values.lock().unwrap() = map.collect();
        fake
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn live(&self) -> usize {
        self.live.lock().unwrap().len()
    }

    fn mint(&self) -> Handle {
        let mut minted = self.minted.lock().unwrap();
        *minted = minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
        self.live.lock().unwrap().push(handle);
        handle
    }

    fn exception(member: &str) -> AutomationError {
        AutomationError::Exception {
            member: member.to_owned(),
            source: None,
            description: Some("The value is out of range".to_owned()),
            code: REFUSED_CODE,
            scode: 0,
        }
    }

    fn not_found(member: &str, access: Access) -> AutomationError {
        AutomationError::MemberNotFound {
            member: member.to_owned(),
            access,
            hresult: DISP_E_MEMBERNOTFOUND,
        }
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, _: &[Value]) -> Result<Value, AutomationError> {
        assert_eq!(target, Target::Root);
        self.log.lock().unwrap().push(format!("get {name}"));
        match name {
            "Shy" => Err(Self::exception(name)),
            "Driver" => Ok(Value::Object(self.mint())),
            _ => {
                let value = self.values.lock().unwrap().get(name).cloned();
                value.ok_or_else(|| Self::not_found(name, Access::Get))
            }
        }
    }

    fn call(&self, _: Target, name: &str, _: &[Value]) -> Result<Value, AutomationError> {
        Err(Self::not_found(name, Access::Call))
    }

    fn put(&self, target: Target, name: &str, value: Value) -> Result<(), AutomationError> {
        assert_eq!(target, Target::Root);
        self.log.lock().unwrap().push(format!("put {name} = {value:?}"));
        match name {
            "Broken" => Err(Self::exception(name)),
            "Fixed" => Err(Self::not_found(name, Access::Put)),
            // Taken with no error and no change, like an enumeration value that does not exist.
            "Stubborn" | "Driver" => Ok(()),
            _ => {
                self.values.lock().unwrap().insert(name.to_owned(), value);
                Ok(())
            }
        }
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        let mut live = self.live.lock().unwrap();
        let at = live.iter().position(|h| *h == handle);
        let removed = at.map(|at| live.remove(at));
        removed.map(|_| ()).ok_or(AutomationError::StaleHandle { handle })
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }

    fn type_identity(&self, target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        let name = if target == Target::Root { "Gear" } else { "Spoke" };
        Ok(Some(TypeIdentity { name: name.to_owned(), library: "DemoLib".to_owned() }))
    }
}

fn gear() -> ObjectType {
    ObjectType { name: "Gear".to_owned(), library: "DemoLib".to_owned() }
}

fn spoke() -> Option<ObjectType> {
    Some(ObjectType { name: "Spoke".to_owned(), library: "DemoLib".to_owned() })
}

fn readable(_: &ObjectType) -> Result<SetPlan, GenericRefusal> {
    Ok(SetPlan { readable: true })
}

fn request(member: &str, value: GenericArg) -> SetRequest {
    let (target, member) = (GenericTarget::Application, member.to_owned());
    SetRequest { target, member, value, dry_run: false }
}

fn number(value: f64) -> GenericArg {
    GenericArg::Scalar(Scalar::Number(value))
}

/// Runs one put with a reader that is gone when this returns.
fn run(fake: &Fake, kept: &mut Kept, ask: SetAsk<'_>) -> Result<SetOutcome, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None::<ItemAccess>);
    let mut reader = Reader::new(fake, &mut leftover, &mut item);
    set(&mut reader, kept, ask)
}

/// Runs one put of `asked` with a check that passes, on a property that can be read.
fn put(fake: &Fake, asked: &SetRequest) -> Result<SetOutcome, BackendError> {
    run(fake, &mut Kept::default(), SetAsk { request: asked, check: &readable })
}

fn done(before: Reading, now: Option<Reading>) -> SetOutcome {
    SetOutcome::Done(SetAnswer { target_type: gear(), before, now })
}

#[test]
fn a_put_is_read_before_and_after() {
    let fake = Fake::with(&[("Ratio", Value::Float(2.0))]);
    let outcome = put(&fake, &request("Ratio", number(3.0))).unwrap();
    let read = |n| Some(Reading::Value(GenericValue::Number(n)));
    assert_eq!(outcome, done(Reading::Value(GenericValue::Number(2.0)), read(3.0)));
    assert_eq!(fake.log(), ["get Ratio", "put Ratio = Float(3.0)", "get Ratio"]);
}

#[test]
fn a_put_solid_edge_ignores_reads_back_the_old_value() {
    let fake = Fake::with(&[("Stubborn", Value::Int(0))]);
    let asked = request("Stubborn", GenericArg::Scalar(Scalar::Int(99)));
    let outcome = put(&fake, &asked).unwrap();
    let zero = Reading::Value(GenericValue::Int(0));
    assert_eq!(outcome, done(zero.clone(), Some(zero)));
    assert_eq!(fake.log(), ["get Stubborn", "put Stubborn = Int(99)", "get Stubborn"]);
}

#[test]
fn a_put_that_raises_an_exception_fails_and_is_not_read_again() {
    let fake = Fake::with(&[("Broken", Value::Float(1.0))]);
    let error = put(&fake, &request("Broken", number(3.0))).unwrap_err();
    assert_eq!(
        error,
        BackendError::Failed {
            cause: "Gear.Broken failed: Broken raised an exception: The value is out of range \
                    (code 1001)"
                .to_owned()
        }
    );
    assert_eq!(fake.log(), ["get Broken", "put Broken = Float(3.0)"]);
}

#[test]
fn a_put_solid_edge_refuses_is_a_refusal() {
    let fake = Fake::with(&[("Fixed", Value::Float(1.0))]);
    let outcome = put(&fake, &request("Fixed", number(3.0))).unwrap();
    assert_eq!(
        outcome,
        SetOutcome::Refused(GenericRefusal::LiveRefused {
            at: MemberRef { object: gear(), member: "Fixed".to_owned() },
            reason: LiveReason::MemberNotFound,
            argument: None,
        })
    );
}

#[test]
fn a_read_that_fails_does_not_stop_the_put() {
    let fake = Fake::default();
    let outcome = put(&fake, &request("Shy", number(3.0))).unwrap();
    let SetOutcome::Done(answer) = outcome else { panic!("{outcome:?}") };
    let failed = Reading::Failed(
        "Gear.Shy failed: Shy raised an exception: The value is out of range (code 1001)"
            .to_owned(),
    );
    assert_eq!(answer.before, failed);
    assert_eq!(answer.now, Some(failed));
    assert_eq!(fake.log(), ["get Shy", "put Shy = Float(3.0)", "get Shy"]);
}

#[test]
fn a_property_that_cannot_be_read_is_only_put() {
    let fake = Fake::default();
    let asked = request("Ratio", number(3.0));
    let write_only = |_: &ObjectType| Ok(SetPlan { readable: false });
    let outcome = run(&fake, &mut Kept::default(), SetAsk { request: &asked, check: &write_only });
    assert_eq!(outcome.unwrap(), done(Reading::NotReadable, Some(Reading::NotReadable)));
    assert_eq!(fake.log(), ["put Ratio = Float(3.0)"]);
}

#[test]
fn an_object_value_is_put_and_objects_read_are_given_back() {
    let fake = Fake::default();
    let mut kept = Kept::default();
    let wheel = fake.mint();
    kept.add(wheel);
    let text = HandleText::parse(&wheel.to_string()).unwrap();
    let asked = request("Driver", GenericArg::Handle(text));
    let outcome = run(&fake, &mut kept, SetAsk { request: &asked, check: &readable }).unwrap();
    assert_eq!(outcome, done(Reading::Object(spoke()), Some(Reading::Object(spoke()))));
    let sent = format!("put Driver = {:?}", Value::Object(wheel));
    assert_eq!(fake.log(), ["get Driver".to_owned(), sent, "get Driver".to_owned()]);
    assert_eq!((fake.live(), kept.len()), (1, 1), "only the kept value lives on");
}

#[test]
fn a_dry_run_reads_and_sends_no_put() {
    let fake = Fake::with(&[("Ratio", Value::Float(2.0))]);
    let asked = SetRequest { dry_run: true, ..request("Ratio", number(3.0)) };
    let outcome = put(&fake, &asked).unwrap();
    assert_eq!(outcome, done(Reading::Value(GenericValue::Number(2.0)), None));
    assert_eq!(fake.log(), ["get Ratio"]);
}

#[test]
fn nothing_is_read_or_sent_before_the_checks_pass() {
    let fake = Fake::with(&[("Ratio", Value::Float(2.0))]);
    let refusal = GenericRefusal::NoActiveDocument;
    let seen = Mutex::new(Vec::new());
    let check = |t: &ObjectType| {
        seen.lock().unwrap().push(t.clone());
        Err(refusal.clone())
    };
    let asked = request("Ratio", number(3.0));
    let outcome = run(&fake, &mut Kept::default(), SetAsk { request: &asked, check: &check });
    assert_eq!(outcome.unwrap(), SetOutcome::Refused(refusal));
    assert_eq!(*seen.lock().unwrap(), [gear()]);
    // A handle not kept is refused before the target is even looked at.
    let unknown = HandleText::parse("obj-1-1-9-1").unwrap();
    let asked = request("Driver", GenericArg::Handle(unknown.clone()));
    assert_eq!(
        put(&fake, &asked).unwrap(),
        SetOutcome::Refused(GenericRefusal::UnknownHandle {
            handle: unknown,
            place: HandlePlace::Value
        })
    );
    assert!(fake.log().is_empty(), "{:?}", fake.log());
}
