// SPDX-License-Identifier: MIT OR Apache-2.0
//! The body's volume against the scripted double (issue 63): computed through
//! `Model.ComputePhysicalPropertiesWithSpecifiedDensity` with the arguments typed as declared,
//! the fallback to `Body.Volume` for each reason, and the errors that stay errors.

use se_com::automation::{AutomationError, Value};

use super::fake::{Answer, Fake, busy, disconnected, refused, timeout};
use super::{DOC, extrude_inch, model, sketched, step};
use crate::backend::com::modeling::volume::{PHYSICAL_PROPERTIES, VolumeRead, body_volume};
use crate::backend::com::modeling::{Registry, part_new};
use crate::backend::modeling::{Needs, VolumeAccuracy};
use crate::backend::{BackendError, ErrorKind};

/// The computed volume and `Body.Volume` in the scripted answers (cubic metres).
const COMPUTED: f64 = 2.512_345e-6;
const BODY: f64 = 2.5e-6;
/// A status other than 0.
const STATUS_FAILED: i64 = 1;
/// The call as logged: density 1, accuracy 0.9999, three `double*`, six arrays of doubles,
/// `RelativeAccuracyAchieved` and `Status`.
const SENT: &str = "call_by_ref model.ComputePhysicalPropertiesWithSpecifiedDensity(1,0.9999,\
    byref F64,byref F64,byref F64,byref F64[],byref F64[],byref F64[],byref F64[],byref F64[],\
    byref F64[],byref F64,byref I32)";

/// The by-reference outputs the method leaves: `volume` first, `status` last.
pub(super) fn outputs(volume: Value, status: i64) -> Value {
    let point = || Value::Array(vec![Value::Float(0.0); 3]);
    let mut out = vec![volume, Value::Float(1.0e-3), Value::Float(2.5e-6)];
    out.extend((0..6).map(|_| point()));
    out.push(Value::Float(0.0));
    out.push(Value::Int(status));
    Value::Array(out)
}

/// The model with one model whose body answers [`BODY`]; the method is not scripted.
fn with_body() -> Fake {
    let mut f = model();
    f.val("models", "Count", Value::Int(1));
    f.val("body", "Volume", Value::Float(BODY));
    f
}

/// `with_body` with the method answering [`COMPUTED`] and status 0.
fn computing() -> Fake {
    let mut f = with_body();
    f.val("model", PHYSICAL_PROPERTIES, outputs(Value::Float(COMPUTED), 0));
    f
}

/// The volume of `doc-1` read as `se_variable_set` reads it; the log starts at the read.
fn read(fake: &Fake) -> Result<VolumeRead, BackendError> {
    let mut registry = Registry::default();
    step(fake, &mut registry, part_new).unwrap();
    fake.clear_log();
    step(fake, &mut registry, |reader, registry| {
        let doc = registry.doc(DOC, Needs::Part)?;
        body_volume(reader, doc)
    })
}

#[test]
fn the_volume_is_computed_at_the_named_accuracy_with_typed_outputs() {
    let fake = computing();
    let read = read(&fake).unwrap();
    assert_eq!(read, VolumeRead { volume: Some(COMPUTED), accuracy: VolumeAccuracy::Accurate });
    let log = fake.log();
    assert_eq!(log.iter().filter(|l| *l == SENT).count(), 1, "{log:?}");
    assert!(!log.iter().any(|l| l == "get body.Volume"), "{log:?}");
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn each_refusal_falls_back_to_the_approximate_body_volume() {
    let not_a_number = outputs(Value::Empty, 0);
    let cases: [(&str, Option<Answer>); 6] = [
        ("not found", None),
        ("an exception", Some(Answer::Fail(refused))),
        ("a failed status", Some(Answer::Val(outputs(Value::Float(COMPUTED), STATUS_FAILED)))),
        ("no number", Some(Answer::Val(not_a_number))),
        ("no volume", Some(Answer::Val(outputs(Value::Float(0.0), 0)))),
        ("no outputs", Some(Answer::Val(Value::Empty))),
    ];
    for (why, answer) in cases {
        let mut fake = with_body();
        if let Some(answer) = answer {
            fake.set("model", PHYSICAL_PROPERTIES, answer);
        }
        let read = read(&fake).unwrap();
        let approximate = VolumeRead { volume: Some(BODY), accuracy: VolumeAccuracy::Approximate };
        assert_eq!(read, approximate, "{why}");
        let log = fake.log();
        let asked = log.iter().position(|l| l == SENT);
        let fallback = log.iter().position(|l| l == "get body.Volume");
        assert!(asked.is_some() && asked < fallback, "{why}: {log:?}");
        assert_eq!(fake.live_names(), ["doc"], "{why}");
    }
}

#[test]
fn busy_a_timeout_and_a_lost_connection_stay_errors() {
    let cases: [(fn() -> AutomationError, ErrorKind); 3] = [
        (busy, ErrorKind::Busy),
        (timeout, ErrorKind::Timeout),
        (disconnected, ErrorKind::Disconnected),
    ];
    for (error, kind) in cases {
        let mut fake = with_body();
        fake.fail("model", PHYSICAL_PROPERTIES, error);
        let err = read(&fake).unwrap_err();
        assert_eq!(err.kind(), kind, "{err}");
        assert!(!fake.log().iter().any(|l| l == "get body.Volume"), "{:?}", fake.log());
    }
}

#[test]
fn an_unanswered_body_volume_is_none_and_not_approximate() {
    let mut fake = with_body();
    fake.fail("body", "Volume", refused);
    assert_eq!(read(&fake).unwrap(), VolumeRead::default());
}

#[test]
fn a_model_without_a_body_is_not_asked_for_a_volume() {
    let mut fake = computing();
    fake.val("model", "Body", Value::Nothing);
    assert_eq!(read(&fake).unwrap(), VolumeRead::default());
    assert!(!fake.log().iter().any(|l| l.starts_with("call_by_ref")), "{:?}", fake.log());
}

#[test]
fn a_feature_reports_the_computed_volume_as_accurate_and_the_body_volume_as_approximate() {
    let fake = computing();
    let mut registry = sketched(&fake, false);
    let done = extrude_inch(&fake, &mut registry).unwrap();
    let read = (done.volume, done.volume_accuracy, done.shells);
    assert_eq!(read, (Some(COMPUTED), VolumeAccuracy::Accurate, Some(1)));
    assert!(fake.log().iter().any(|l| l == SENT), "{:?}", fake.log());
    assert_eq!(fake.live_names(), ["doc", "profile"]);

    let fake = model();
    let mut registry = sketched(&fake, false);
    let done = extrude_inch(&fake, &mut registry).unwrap();
    let read = (done.volume, done.volume_accuracy);
    assert_eq!(read, (Some(BODY), VolumeAccuracy::Approximate));
}
