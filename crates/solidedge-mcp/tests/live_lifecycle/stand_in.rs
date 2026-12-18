// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_lifecycle.rs` and `live_export.rs`: it opens, saves and
//! closes documents in memory, keeps the registry, and records every request that reached it.
//! An export writes the scripted bytes, if any, to the new file and checks it as the real
//! backend does. Every name is invented.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use solidedge_mcp::backend::export::{DocState, check_file};
use solidedge_mcp::backend::{
    self as b, Backend, BackendError, CloseSpec, Closed, DialogInfo, DocId, DocumentKind,
    DocumentRead, DocumentRef, DocumentRefusal, ExportSpec, Exported, ListOptions, OpenSpec,
    Opened, Outcome, Page, Registered, SaveSpec, Saved,
};

/// The file the stand-in's documents are saved in, unless saved as another.
pub(crate) const OWN_FILE: &str = r"C:\Work\cover.par";

/// What the stand-in holds and was sent.
#[derive(Debug, Default)]
pub(crate) struct Script {
    pub(crate) registry: Registered,
    /// Every request that reached the stand-in, in order.
    pub(crate) sent: Vec<String>,
    /// The refusal of the next document call, when set.
    pub(crate) refusal: Option<DocumentRefusal>,
    /// What an export writes to its new file; nothing is written when `None`.
    pub(crate) written: Option<Vec<u8>>,
}

/// A [`Backend`] that only opens, saves and closes documents, in memory.
#[derive(Debug, Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

fn unsupported<T>() -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: "this in the stand-in".to_owned() })
}

impl StandIn {
    /// Record `what` and answer the scripted refusal, if any.
    fn take(&self, what: String) -> Option<DocumentRefusal> {
        let mut s = self.0.lock().unwrap();
        s.sent.push(what);
        s.refusal.take()
    }
}

impl Backend for StandIn {
    fn status(&self) -> Result<b::AppStatus, BackendError> {
        unsupported()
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
        self.0.lock().unwrap().sent.push("variable_set".to_owned());
        unsupported()
    }

    fn part_new(&self) -> Result<b::NewPart, BackendError> {
        unsupported()
    }

    fn sketch(&self, _: &b::SketchSpec) -> Result<b::SketchDone, BackendError> {
        self.0.lock().unwrap().sent.push("sketch".to_owned());
        unsupported()
    }

    fn extrude(&self, _: &b::ExtrudeSpec) -> Result<b::FeatureDone, BackendError> {
        self.0.lock().unwrap().sent.push("extrude".to_owned());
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
        self.0.lock().unwrap().sent.push("view".to_owned());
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
        if let Some(refusal) = self.take(format!("open {}", spec.path)) {
            return Ok(Err(refusal));
        }
        let mut s = self.0.lock().unwrap();
        let last = s.registry.documents.iter().map(|d| d.0).max().unwrap_or(0);
        let id = DocId(last.checked_add(1).unwrap());
        s.registry.documents.push(id);
        s.registry.opened.push((id, DocumentKind::Part));
        let (kind, read_only, full_path) = (DocumentKind::Part, Some(false), spec.path.clone());
        Ok(Ok(Opened { id, kind, read_only, full_path, already: false }))
    }

    fn document_save(&self, spec: &SaveSpec) -> Result<Outcome<Saved>, BackendError> {
        let shown = spec.target.as_deref().unwrap_or("its own file");
        if let Some(refusal) = self.take(format!("save {} to {shown}", spec.document)) {
            return Ok(Err(refusal));
        }
        let expected = spec.target.clone().unwrap_or_else(|| OWN_FILE.to_owned());
        Ok(Ok(Saved {
            document: spec.document,
            saved_as: spec.target.is_some(),
            expected: expected.clone(),
            dirty: Some(false),
            full_path: Some(expected),
            file_bytes: Some(4096),
        }))
    }

    fn document_close(&self, spec: &CloseSpec) -> Result<Outcome<Closed>, BackendError> {
        let what = format!("close {} discard {}", spec.document, spec.discard);
        if let Some(refusal) = self.take(what) {
            return Ok(Err(refusal));
        }
        let mut s = self.0.lock().unwrap();
        s.registry.documents.retain(|d| *d != spec.document);
        s.registry.opened.retain(|(d, _)| *d != spec.document);
        Ok(Ok(Closed {
            document: spec.document,
            name: Some("cover.par".to_owned()),
            full_path: Some(OWN_FILE.to_owned()),
            had_changes: Some(spec.discard),
            count_before: Some(2),
            count_after: Some(1),
        }))
    }

    fn document_export(&self, spec: &ExportSpec) -> Result<Outcome<Exported>, BackendError> {
        if let Some(refusal) = self.take(format!("export {} to {}", spec.document, spec.path)) {
            return Ok(Err(refusal));
        }
        let written = self.0.lock().unwrap().written.clone();
        if let Some(bytes) = written {
            std::fs::write(&spec.path, bytes).unwrap();
        }
        let state = DocState { full_path: Some(OWN_FILE.to_owned()), dirty: Some(false) };
        Ok(Ok(Exported {
            document: spec.document,
            format: spec.format,
            path: spec.path.clone(),
            before: state.clone(),
            after: state,
            file: check_file(Path::new(&spec.path), spec.format),
        }))
    }
}
