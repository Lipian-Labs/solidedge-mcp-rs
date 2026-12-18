// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_set.rs`: it plays the COM side of `se_set` (the target's
//! live type, kept handles, the property's value before and after) and records every read and
//! put it was asked for after the check passed. Every name is invented.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use solidedge_mcp::backend::generic::{
    GenericArg, GenericTarget, GenericValue, HandlePlace, ObjectType, Reading, Scalar, SetAnswer,
};
use solidedge_mcp::backend::{
    self as b, Backend, BackendError, DialogInfo, DocumentRead, DocumentRef, GenericRefusal,
    ListOptions, Page, SetCheck, SetOutcome, SetRequest,
};

/// The library of every invented type.
pub(crate) const DEMO: &str = "DemoLib";
/// The handle a `Gear` is kept under.
pub(crate) const GEAR_HANDLE: &str = "obj-1-1-1-1";
/// The handle a `Spoke` is kept under.
pub(crate) const SPOKE_HANDLE: &str = "obj-1-1-2-1";
/// The property the stand-in takes puts for and leaves unchanged, like an enumeration value
/// Solid Edge does not know.
pub(crate) const IGNORED: &str = "Turn";

pub(crate) fn object(name: &str) -> ObjectType {
    ObjectType { name: name.to_owned(), library: DEMO.to_owned() }
}

/// What the stand-in holds and what it was asked.
#[derive(Debug, Default)]
pub(crate) struct Script {
    /// Kept handles and their types.
    pub(crate) kept: BTreeMap<String, ObjectType>,
    /// The properties' values, by name.
    pub(crate) values: BTreeMap<String, Reading>,
    /// Every read and put sent, as "get Ratio" or "put Ratio".
    pub(crate) log: Vec<String>,
}

/// A [`Backend`] that plays the COM side of `se_set`.
#[derive(Debug, Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

impl StandIn {
    /// A stand-in keeping a `Gear` and a `Spoke`, the gear's ratio 2, its turn 0.
    pub(crate) fn seeded() -> Self {
        let mut s = Script::default();
        s.kept.insert(GEAR_HANDLE.to_owned(), object("Gear"));
        s.kept.insert(SPOKE_HANDLE.to_owned(), object("Spoke"));
        s.values.insert("Ratio".to_owned(), Reading::Value(GenericValue::Number(2.0)));
        s.values.insert(IGNORED.to_owned(), Reading::Value(GenericValue::Int(0)));
        s.values.insert("Driver".to_owned(), Reading::Object(Some(object("Spoke"))));
        Self(Mutex::new(s))
    }

    pub(crate) fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.clone()
    }

    /// The live type of the target, or the refusal for it.
    fn target_type(&self, target: &GenericTarget) -> Result<ObjectType, GenericRefusal> {
        match target {
            GenericTarget::Application => Ok(object("Application")),
            GenericTarget::ActiveDocument => Err(GenericRefusal::NoActiveDocument),
            GenericTarget::Handle(h) => {
                self.0.lock().unwrap().kept.get(h.as_str()).cloned().ok_or_else(|| {
                    GenericRefusal::UnknownHandle { handle: h.clone(), place: HandlePlace::Target }
                })
            }
        }
    }

    /// A read of `member`, logged; `readable` false answers that it cannot be read.
    fn read(&self, member: &str, readable: bool) -> Reading {
        if !readable {
            return Reading::NotReadable;
        }
        let mut s = self.0.lock().unwrap();
        s.log.push(format!("get {member}"));
        s.values.get(member).cloned().unwrap_or(Reading::Failed("no value".to_owned()))
    }

    /// A put of `value` into `member`, logged.
    fn put(&self, member: &str, value: &GenericArg) {
        let mut s = self.0.lock().unwrap();
        s.log.push(format!("put {member}"));
        let reading = match value {
            GenericArg::Scalar(Scalar::Bool(v)) => Reading::Value(GenericValue::Bool(*v)),
            GenericArg::Scalar(Scalar::Int(v)) => Reading::Value(GenericValue::Int(*v)),
            GenericArg::Scalar(Scalar::Number(v)) => Reading::Value(GenericValue::Number(*v)),
            GenericArg::Scalar(Scalar::Text(v)) => Reading::Value(GenericValue::Text(v.clone())),
            GenericArg::Handle(h) => Reading::Object(s.kept.get(h.as_str()).cloned()),
            _ => Reading::Value(GenericValue::Nothing),
        };
        if member != IGNORED {
            s.values.insert(member.to_owned(), reading);
        }
    }

    fn answer(
        &self,
        request: &SetRequest,
        check: SetCheck<'_>,
    ) -> Result<SetAnswer, GenericRefusal> {
        if let GenericArg::Handle(h) = &request.value
            && !self.0.lock().unwrap().kept.contains_key(h.as_str())
        {
            let place = HandlePlace::Value;
            return Err(GenericRefusal::UnknownHandle { handle: h.clone(), place });
        }
        let target_type = self.target_type(&request.target)?;
        let plan = check(&target_type)?;
        let before = self.read(&request.member, plan.readable);
        if request.dry_run {
            return Ok(SetAnswer { target_type, before, now: None });
        }
        self.put(&request.member, &request.value);
        let now = Some(self.read(&request.member, plan.readable));
        Ok(SetAnswer { target_type, before, now })
    }
}

fn unsupported<T>() -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: "this read in the se_set stand-in".into() })
}

impl Backend for StandIn {
    fn generic_set(
        &self,
        request: &SetRequest,
        check: SetCheck<'_>,
    ) -> Result<SetOutcome, BackendError> {
        Ok(match self.answer(request, check) {
            Ok(answer) => SetOutcome::Done(answer),
            Err(refusal) => SetOutcome::Refused(refusal),
        })
    }

    fn status(&self) -> Result<b::AppStatus, BackendError> {
        unsupported()
    }

    fn documents(&self, _: ListOptions) -> Result<b::DocumentList, BackendError> {
        unsupported()
    }

    fn active_document(&self) -> Result<Option<b::DocumentInfo>, BackendError> {
        Ok(None)
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }

    fn call_timeout(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn property_sets(
        &self,
        _: &DocumentRef,
        _: Page,
    ) -> Result<DocumentRead<b::PropertySetList>, BackendError> {
        unsupported()
    }

    fn properties(
        &self,
        _: &DocumentRef,
        _: &str,
        _: Page,
    ) -> Result<DocumentRead<b::SetLookup>, BackendError> {
        unsupported()
    }

    fn variables(
        &self,
        _: &DocumentRef,
        _: &b::VariableQuery,
    ) -> Result<DocumentRead<b::VariableTable>, BackendError> {
        unsupported()
    }

    fn occurrences(
        &self,
        _: &DocumentRef,
        _: &b::OccurrenceOptions,
    ) -> Result<DocumentRead<b::OccurrenceTree>, BackendError> {
        unsupported()
    }

    fn bom(
        &self,
        _: &DocumentRef,
        _: &b::BomOptions,
    ) -> Result<DocumentRead<b::Bom>, BackendError> {
        unsupported()
    }

    fn selection(
        &self,
        _: &DocumentRef,
        _: Page,
    ) -> Result<DocumentRead<b::Selection>, BackendError> {
        unsupported()
    }

    fn features(
        &self,
        _: &DocumentRef,
        _: Page,
    ) -> Result<DocumentRead<b::FeatureList>, BackendError> {
        unsupported()
    }

    fn modeling_registry(&self) -> b::Registered {
        b::Registered::default()
    }

    fn variable_set(&self, _: &b::VariableSetSpec) -> Result<b::VariableSetDone, BackendError> {
        unsupported()
    }

    fn part_new(&self) -> Result<b::NewPart, BackendError> {
        unsupported()
    }

    fn sketch(&self, _: &b::SketchSpec) -> Result<b::SketchDone, BackendError> {
        unsupported()
    }

    fn extrude(&self, _: &b::ExtrudeSpec) -> Result<b::FeatureDone, BackendError> {
        unsupported()
    }

    fn revolve(&self, _: &b::RevolveSpec) -> Result<b::FeatureDone, BackendError> {
        unsupported()
    }

    fn cut_extrude(&self, _: &b::CutExtrudeSpec) -> Result<b::CutDone, BackendError> {
        unsupported()
    }

    fn cut_revolve(&self, _: &b::CutRevolveSpec) -> Result<b::CutDone, BackendError> {
        unsupported()
    }

    fn view(&self, _: &b::ViewSpec) -> Result<b::ViewImage, BackendError> {
        unsupported()
    }

    fn drawing(&self, _: &b::DrawingSpec) -> Result<b::DrawingDone, BackendError> {
        unsupported()
    }

    fn drives(
        &self,
        _: &DocumentRef,
        _: &b::drives::DrivesOptions,
    ) -> Result<b::drives::DrivesRead, BackendError> {
        unsupported()
    }
}
