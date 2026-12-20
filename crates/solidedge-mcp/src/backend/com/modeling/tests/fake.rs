// SPDX-License-Identifier: MIT OR Apache-2.0
//! A scripted object model for the modeling tests. Answers are kept per (object, member); a
//! member with arguments is looked up with its arguments first (`Item(3)`), then by name
//! alone. Objects are minted as handles and counted while live. A put becomes the property's
//! next answer and may trigger a scripted effect on another property. Every get, call and put
//! is logged with its arguments, objects shown by their scripted names. A call with
//! by-reference arguments is logged with each one's kind (`byref F64`, `byref F64[]`); its
//! answer is looked up with its arguments as logged first, then by name, and an array value
//! gives the by-reference outputs.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::{Access, Argument, AutomationError, CallOutputs, Handle, Target, Value};

use crate::backend::DialogInfo;
use crate::backend::com::Automation;

/// What a member answers.
#[derive(Clone)]
pub(in crate::backend::com) enum Answer {
    /// A plain value.
    Val(Value),
    /// A new object with this scripted name.
    Obj(String),
    /// An error.
    Fail(fn() -> AutomationError),
}

/// A member Solid Edge does not know.
pub(in crate::backend::com) fn missing() -> AutomationError {
    AutomationError::MemberNotFound {
        member: "x".to_owned(),
        access: Access::Get,
        hresult: 0x8002_0003_u32 as i32,
    }
}

/// Solid Edge refused the member with an exception.
pub(in crate::backend::com) fn refused() -> AutomationError {
    AutomationError::Exception {
        member: "x".to_owned(),
        source: None,
        description: Some("refused".to_owned()),
        code: 0,
        scode: 0x8000_4005_u32 as i32,
    }
}

/// Solid Edge did not answer in time.
pub(in crate::backend::com) fn timeout() -> AutomationError {
    AutomationError::Timeout { member: "x".to_owned(), waited: Duration::from_millis(250) }
}

/// Solid Edge went away.
pub(in crate::backend::com) fn disconnected() -> AutomationError {
    AutomationError::Disconnected { member: "x".to_owned(), hresult: 0x8001_0108_u32 as i32 }
}

/// The object behind a handle went away (its document was closed) while Solid Edge stays.
pub(in crate::backend::com) fn gone() -> AutomationError {
    AutomationError::ObjectGone { member: "x".to_owned(), hresult: 0x8001_0108_u32 as i32 }
}

/// Solid Edge kept refusing the call as busy.
pub(in crate::backend::com) fn busy() -> AutomationError {
    AutomationError::ServerBusy {
        member: "x".to_owned(),
        waited: Duration::from_millis(4500),
        hresult: 0x8001_010A_u32 as i32,
    }
}

/// When `on` (object, member) is put or called, `then` (object, member) answers `value`.
struct Effect {
    on: (String, String),
    then: (String, String),
    value: Value,
}

/// A put of `on` (object, member) fails with `error`.
struct PutError {
    on: (String, String),
    error: fn() -> AutomationError,
}

#[derive(Default)]
pub(in crate::backend::com) struct Fake {
    answers: Mutex<HashMap<(String, String), Answer>>,
    refused_puts: Vec<(String, String)>,
    put_errors: Vec<PutError>,
    effects: Vec<Effect>,
    live: Mutex<HashMap<Handle, String>>,
    minted: Mutex<u32>,
    log: Mutex<Vec<String>>,
}

fn key(object: &str, member: &str) -> (String, String) {
    (object.to_owned(), member.to_owned())
}

impl Fake {
    pub(in crate::backend::com) fn set(&mut self, object: &str, member: &str, answer: Answer) {
        self.answers.get_mut().unwrap().insert(key(object, member), answer);
    }

    pub(in crate::backend::com) fn val(&mut self, object: &str, member: &str, value: Value) {
        self.set(object, member, Answer::Val(value));
    }

    pub(in crate::backend::com) fn obj(&mut self, object: &str, member: &str, name: &str) {
        self.set(object, member, Answer::Obj(name.to_owned()));
    }

    pub(in crate::backend::com) fn fail(
        &mut self,
        object: &str,
        member: &str,
        error: fn() -> AutomationError,
    ) {
        self.set(object, member, Answer::Fail(error));
    }

    pub(in crate::backend::com) fn unset(&mut self, object: &str, member: &str) {
        self.answers.get_mut().unwrap().remove(&key(object, member));
    }

    /// A put of `member` on `object` is refused with an exception.
    pub(in crate::backend::com) fn refuse_put(&mut self, object: &str, member: &str) {
        self.refused_puts.push(key(object, member));
    }

    /// A put of `member` on `object` fails with `error`.
    pub(in crate::backend::com) fn fail_put(
        &mut self,
        object: &str,
        member: &str,
        error: fn() -> AutomationError,
    ) {
        self.put_errors.push(PutError { on: key(object, member), error });
    }

    /// See [`Effect`].
    pub(in crate::backend::com) fn effect(
        &mut self,
        on: (&str, &str),
        then: (&str, &str),
        value: Value,
    ) {
        self.effects.push(Effect { on: key(on.0, on.1), then: key(then.0, then.1), value });
    }

    /// Drop every effect a put or call on `object` has.
    pub(in crate::backend::com) fn no_effects_on(&mut self, object: &str) {
        self.effects.retain(|e| e.on.0 != object);
    }

    /// The scripted names of the live objects, sorted.
    pub(in crate::backend::com) fn live_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.live.lock().unwrap().values().cloned().collect();
        names.sort();
        names
    }

    pub(in crate::backend::com) fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub(in crate::backend::com) fn clear_log(&self) {
        self.log.lock().unwrap().clear();
    }

    fn name_of(&self, target: Target) -> Result<String, AutomationError> {
        match target {
            Target::Root => Ok("app".to_owned()),
            Target::Object(h) => match self.live.lock().unwrap().get(&h) {
                Some(name) => Ok(name.clone()),
                None => Err(AutomationError::StaleHandle { handle: h }),
            },
        }
    }

    fn shown(&self, value: &Value) -> String {
        let live = self.live.lock().unwrap();
        let object = |h: &Handle| live.get(h).cloned().unwrap_or_else(|| "stale".to_owned());
        match value {
            Value::Int(n) => n.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Str(s) => s.clone(),
            Value::Object(h) => object(h),
            Value::ObjectArray(hs) => {
                format!("objects[{}]", hs.iter().map(object).collect::<Vec<_>>().join(","))
            }
            other => format!("{other:?}"),
        }
    }

    /// An argument as logged: a value as [`Fake::shown`] shows it, a by-reference one by its
    /// kind, with its start value when it has one.
    fn shown_argument(&self, argument: &Argument) -> String {
        match argument {
            Argument::Value(value) => self.shown(value),
            Argument::ByRef(byref) => {
                let array = if byref.kind.array { "[]" } else { "" };
                let start = byref.start.as_ref().map(|v| format!("={}", self.shown(v)));
                format!("byref {:?}{array}{}", byref.kind.element, start.unwrap_or_default())
            }
        }
    }

    fn apply(&self, object: &str, member: &str) {
        let mut answers = self.answers.lock().unwrap();
        for e in self.effects.iter().filter(|e| e.on == key(object, member)) {
            answers.insert(e.then.clone(), Answer::Val(e.value.clone()));
        }
    }

    fn mint(&self, name: &str) -> Handle {
        let mut minted = self.minted.lock().unwrap();
        *minted = minted.wrapping_add(1);
        let handle: Handle = format!("obj-1-1-{}-1", *minted).parse().unwrap();
        self.live.lock().unwrap().insert(handle, name.to_owned());
        handle
    }

    fn resolve(
        &self,
        kind: &str,
        target: Target,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        let object = self.name_of(target)?;
        let member = if args.is_empty() {
            name.to_owned()
        } else {
            let shown: Vec<String> = args.iter().map(|a| self.shown(a)).collect();
            format!("{name}({})", shown.join(","))
        };
        self.log.lock().unwrap().push(format!("{kind} {object}.{member}"));
        let answer = {
            let answers = self.answers.lock().unwrap();
            let exact = answers.get(&key(&object, &member));
            exact.or_else(|| answers.get(&key(&object, name))).cloned()
        };
        match answer {
            None => Err(missing()),
            Some(Answer::Fail(f)) => Err(f()),
            Some(Answer::Val(v)) => {
                self.apply(&object, name);
                Ok(v)
            }
            Some(Answer::Obj(id)) => {
                self.apply(&object, name);
                Ok(Value::Object(self.mint(&id)))
            }
        }
    }
}

impl Automation for Fake {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("get", target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        self.resolve("call", target, name, args)
    }

    fn put(&self, target: Target, name: &str, value: Value) -> Result<(), AutomationError> {
        let object = self.name_of(target)?;
        let shown = self.shown(&value);
        self.log.lock().unwrap().push(format!("put {object}.{name}={shown}"));
        if self.refused_puts.contains(&key(&object, name)) {
            return Err(refused());
        }
        if let Some(failing) = self.put_errors.iter().find(|p| p.on == key(&object, name)) {
            return Err((failing.error)());
        }
        self.answers.lock().unwrap().insert(key(&object, name), Answer::Val(value));
        self.apply(&object, name);
        Ok(())
    }

    fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        let object = self.name_of(target)?;
        let shown: Vec<String> = args.iter().map(|a| self.shown_argument(a)).collect();
        let member = format!("{name}({})", shown.join(","));
        self.log.lock().unwrap().push(format!("call_by_ref {object}.{member}"));
        let answer = {
            let answers = self.answers.lock().unwrap();
            let exact = answers.get(&key(&object, &member));
            exact.or_else(|| answers.get(&key(&object, name))).cloned()
        };
        let (value, outputs) = match answer {
            None => return Err(missing()),
            Some(Answer::Fail(f)) => return Err(f()),
            Some(Answer::Val(Value::Array(outputs))) => (Value::Empty, outputs),
            Some(Answer::Val(value)) => (value, Vec::new()),
            Some(Answer::Obj(id)) => (Value::Object(self.mint(&id)), Vec::new()),
        };
        self.apply(&object, name);
        Ok(CallOutputs { value, outputs })
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        match self.live.lock().unwrap().remove(&handle) {
            Some(_) => Ok(()),
            None => Err(AutomationError::StaleHandle { handle }),
        }
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }
}
