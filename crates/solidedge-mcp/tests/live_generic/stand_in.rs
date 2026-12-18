// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_generic.rs`: it plays the COM side of the generic tools
//! (the target's live type, kept handles, answers, by-reference outputs by the kind the check
//! planned) and records what was sent. Every name is invented.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use se_com::automation::ByRefElement;
use solidedge_mcp::backend::generic::{
    CallPlan, GenericAnswer, GenericArg, GenericOutput, GenericTarget, GenericValue, HandlePlace,
    HandleText, KeptObject, MAX_KEPT_HANDLES, ObjectType, OutputParam,
};
use solidedge_mcp::backend::{
    self as b, Backend, BackendError, DialogInfo, DocumentRead, DocumentRef, GenericOutcome,
    GenericRefusal, GenericRequest, ListOptions, MemberCheck, Page, ReleaseOutcome, ReleaseRequest,
};

/// The library of every invented type.
pub(crate) const DEMO: &str = "DemoLib";
/// The handle `Application.Documents` is kept under.
pub(crate) const DOCUMENTS_HANDLE: &str = "obj-1-1-1-1";
/// The handle `Documents.Item` is kept under.
pub(crate) const DOCUMENT_HANDLE: &str = "obj-1-1-2-1";
/// The handles an object array output is kept under.
pub(crate) const ITEM_HANDLES: [&str; 2] = ["obj-1-1-3-1", "obj-1-1-4-1"];
/// What a number output holds.
pub(crate) const NUMBER_OUTPUT: f64 = 0.25;
/// What each item of a number array output holds; such an array has [`ARRAY_OUTPUT_ITEMS`].
pub(crate) const ARRAY_OUTPUT_ITEM: f64 = 0.5;
/// How many items a number array output holds.
pub(crate) const ARRAY_OUTPUT_ITEMS: usize = 3;
/// What an integer output and the return value of `Neighbours` hold.
pub(crate) const INTEGER_OUTPUT: i64 = 2;

pub(crate) fn object(name: &str) -> ObjectType {
    ObjectType { name: name.to_owned(), library: DEMO.to_owned() }
}

pub(crate) fn handle(text: &str) -> HandleText {
    HandleText::parse(text).unwrap()
}

/// What the stand-in answers and what it was sent.
#[derive(Debug, Default)]
pub(crate) struct Script {
    /// Kept handles and their types.
    pub(crate) kept: BTreeMap<String, ObjectType>,
    /// The members sent to "Solid Edge", after the check passed.
    pub(crate) sent: Vec<String>,
    /// When set, an answer's objects do not fit beside the kept handles.
    pub(crate) cap_full: bool,
    /// The plan of every call sent.
    pub(crate) plans: Vec<CallPlan>,
    /// The arguments of every call sent.
    pub(crate) args: Vec<Vec<GenericArg>>,
}

/// A [`Backend`] that plays the COM side of the generic tools.
#[derive(Debug, Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

impl StandIn {
    pub(crate) fn sent(&self) -> Vec<String> {
        self.0.lock().unwrap().sent.clone()
    }

    pub(crate) fn plans(&self) -> Vec<CallPlan> {
        self.0.lock().unwrap().plans.clone()
    }

    pub(crate) fn args(&self) -> Vec<Vec<GenericArg>> {
        self.0.lock().unwrap().args.clone()
    }

    /// The first handle among `args`, those in arrays of objects too, that is not kept.
    fn unknown_argument(&self, args: &[GenericArg]) -> Option<(usize, HandleText)> {
        let s = self.0.lock().unwrap();
        let mut handles = args.iter().enumerate().flat_map(|(at, arg)| match arg {
            GenericArg::Handle(h) => vec![(at, h.clone())],
            GenericArg::ObjectArray(hs) => hs.iter().map(|h| (at, h.clone())).collect(),
            _ => Vec::new(),
        });
        handles.find(|(_, h)| !s.kept.contains_key(h.as_str()))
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

    /// Keeps an object of type `name` under `text`.
    fn keep(&self, text: &str, name: &str) -> GenericValue {
        self.0.lock().unwrap().kept.insert(text.to_owned(), object(name));
        GenericValue::Object(KeptObject { handle: handle(text), object_type: Some(object(name)) })
    }

    fn send(&self, member: &str) -> Result<GenericValue, GenericRefusal> {
        let cap_full = {
            let mut s = self.0.lock().unwrap();
            s.sent.push(member.to_owned());
            s.cap_full
        };
        let value = match member {
            "Name" => GenericValue::Text("Demo".to_owned()),
            "Count" | "Neighbours" => GenericValue::Int(INTEGER_OUTPUT),
            "Documents" | "Item" if cap_full => {
                return Err(GenericRefusal::CapReached { kept: MAX_KEPT_HANDLES, more: 1 });
            }
            "Documents" => self.keep(DOCUMENTS_HANDLE, "Documents"),
            "Item" => self.keep(DOCUMENT_HANDLE, "PartDocument"),
            _ => GenericValue::Empty,
        };
        Ok(value)
    }

    /// What "Solid Edge" leaves in an output, by the kind the check planned.
    fn output(&self, param: &OutputParam) -> GenericOutput {
        let value = match (param.kind.element, param.kind.array) {
            (ByRefElement::F64 | ByRefElement::F32, false) => GenericValue::Number(NUMBER_OUTPUT),
            (ByRefElement::F64 | ByRefElement::F32, true) => {
                let item = GenericValue::Number(ARRAY_OUTPUT_ITEM);
                GenericValue::Array(vec![item; ARRAY_OUTPUT_ITEMS])
            }
            (ByRefElement::I32, false) => GenericValue::Int(INTEGER_OUTPUT),
            (ByRefElement::Object, true) => {
                GenericValue::Array(ITEM_HANDLES.iter().map(|h| self.keep(h, "Face")).collect())
            }
            (ByRefElement::Object, false) => GenericValue::Nothing,
            _ => GenericValue::Empty,
        };
        GenericOutput { position: param.position, name: param.name.clone(), value }
    }

    fn answer(
        &self,
        request: &GenericRequest,
        check: MemberCheck<'_>,
    ) -> Result<GenericAnswer, GenericRefusal> {
        let target_type = self.target_type(&request.target)?;
        if let Some((at, handle)) = self.unknown_argument(&request.args) {
            let place = HandlePlace::Argument(at);
            return Err(GenericRefusal::UnknownHandle { handle, place });
        }
        let plan = check(&target_type)?;
        let value = self.send(&request.member)?;
        let outputs = plan.outputs.iter().map(|param| self.output(param)).collect();
        let mut s = self.0.lock().unwrap();
        s.plans.push(plan);
        s.args.push(request.args.clone());
        Ok(GenericAnswer { target_type, value, outputs, kept: s.kept.len() })
    }
}

fn unsupported<T>() -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: "this read in the generic stand-in".into() })
}

impl Backend for StandIn {
    fn generic(
        &self,
        request: &GenericRequest,
        check: MemberCheck<'_>,
    ) -> Result<GenericOutcome, BackendError> {
        Ok(match self.answer(request, check) {
            Ok(answer) => GenericOutcome::Answered(answer),
            Err(refusal) => GenericOutcome::Refused(refusal),
        })
    }

    fn generic_release(&self, request: &ReleaseRequest) -> Result<ReleaseOutcome, BackendError> {
        let mut s = self.0.lock().unwrap();
        let released = match request {
            ReleaseRequest::All => std::mem::take(&mut s.kept).len(),
            ReleaseRequest::Handles(handles) => {
                if let Some(h) = handles.iter().find(|h| !s.kept.contains_key(h.as_str())) {
                    return Ok(ReleaseOutcome::Refused(GenericRefusal::UnknownHandle {
                        handle: h.clone(),
                        place: HandlePlace::Release,
                    }));
                }
                handles.iter().filter(|h| s.kept.remove(h.as_str()).is_some()).count()
            }
        };
        Ok(ReleaseOutcome::Released { released, kept: s.kept.len() })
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
