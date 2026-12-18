// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_alerts.rs`: a scripted `DisplayAlerts` (on, off, not
//! attached; reads that fail, sets that fail), and `se_open` in memory, recording the alerts
//! state each open ran with. Every name is invented.

use std::sync::Mutex;
use std::time::Duration;

use solidedge_mcp::backend::{
    self as b, ActiveDocument, Backend, BackendError, DialogInfo, DocId, DocumentKind,
    DocumentRead, DocumentRef, ListOptions, OpenSpec, Opened, Outcome, Page, Registered,
};

/// What the stand-in holds and was sent.
#[derive(Debug, Default)]
pub(crate) struct Script {
    pub(crate) registry: Registered,
    /// `DisplayAlerts`; `None`: not attached (a set attaches).
    pub(crate) alerts: Option<bool>,
    /// Every read of alerts answers busy.
    pub(crate) read_fails: bool,
    /// Turning alerts off answers busy.
    pub(crate) refuse_off: bool,
    /// How many of the next sets to on answer busy.
    pub(crate) refuse_on: usize,
    /// Every set that took, in order.
    pub(crate) writes: Vec<bool>,
    /// The alerts state each `se_open` ran with.
    pub(crate) opened_with: Vec<Option<bool>>,
    /// `se_open` fails after it was sent.
    pub(crate) open_fails: bool,
}

/// A [`Backend`] with scripted alerts that only opens documents.
#[derive(Debug, Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

/// The error every failure of the stand-in answers.
pub(crate) fn busy() -> BackendError {
    BackendError::Busy { detail: "an invented call".to_owned() }
}

fn unsupported<T>() -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: "this in the stand-in".to_owned() })
}

impl Backend for StandIn {
    fn status(&self) -> Result<b::AppStatus, BackendError> {
        if self.0.lock().unwrap().alerts.is_none() {
            return Err(BackendError::NotRunning { detail: "no invented Solid Edge".to_owned() });
        }
        Ok(b::AppStatus {
            name: Some("Solid Edge".to_owned()),
            version: Some("1.2.3".to_owned()),
            visible: Some(true),
            document_count: Some(0),
            active: ActiveDocument::None,
            dialog: DialogInfo::None,
        })
    }

    fn documents(&self, _: ListOptions) -> Result<b::DocumentList, BackendError> {
        unsupported()
    }

    fn active_document(&self) -> Result<Option<b::DocumentInfo>, BackendError> {
        unsupported()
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

    fn modeling_registry(&self) -> Registered {
        self.0.lock().unwrap().registry.clone()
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

    fn document_open(&self, spec: &OpenSpec) -> Result<Outcome<Opened>, BackendError> {
        let mut s = self.0.lock().unwrap();
        let alerts = s.alerts;
        s.opened_with.push(alerts);
        if s.open_fails {
            return Err(busy());
        }
        let last = s.registry.documents.iter().map(|d| d.0).max().unwrap_or(0);
        let id = DocId(last.checked_add(1).unwrap());
        s.registry.documents.push(id);
        s.registry.opened.push((id, DocumentKind::Part));
        let (kind, read_only, full_path) = (DocumentKind::Part, Some(false), spec.path.clone());
        Ok(Ok(Opened { id, kind, read_only, full_path, already: false }))
    }

    fn alerts(&self) -> Result<Option<bool>, BackendError> {
        let s = self.0.lock().unwrap();
        if s.read_fails { Err(busy()) } else { Ok(s.alerts) }
    }

    fn set_alerts(&self, on: bool) -> Result<(), BackendError> {
        let mut s = self.0.lock().unwrap();
        if !on && s.refuse_off {
            return Err(busy());
        }
        if on && s.refuse_on > 0 {
            s.refuse_on = s.refuse_on.saturating_sub(1);
            return Err(busy());
        }
        s.alerts = Some(on);
        s.writes.push(on);
        Ok(())
    }
}
