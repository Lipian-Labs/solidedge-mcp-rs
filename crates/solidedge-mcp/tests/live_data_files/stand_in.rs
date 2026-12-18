// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_data_files.rs`: it answers `data_files` from a script (the
//! locations a request names, the materials only when asked) and records each request; every
//! other read is unsupported. Every name is invented.

use std::sync::Mutex;
use std::time::Duration;

use solidedge_mcp::backend::data_files::{DataFilesRead, DataFilesRequest};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, DialogInfo, DocumentInfo, DocumentList,
    DocumentRead, DocumentRef, FeatureList, ListOptions, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, Selection, SetLookup, VariableQuery, VariableTable,
};

/// What the stand-in answers and what it was asked.
#[derive(Default)]
pub(crate) struct Script {
    pub(crate) read: DataFilesRead,
    pub(crate) fail: Option<BackendError>,
    pub(crate) asked: Vec<DataFilesRequest>,
}

#[derive(Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

impl std::fmt::Debug for StandIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StandIn")
    }
}

fn none<T>(what: &str) -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
}

impl Backend for StandIn {
    fn data_files(&self, request: &DataFilesRequest) -> Result<DataFilesRead, BackendError> {
        let mut script = self.0.lock().unwrap();
        script.asked.push(*request);
        if let Some(e) = script.fail.clone() {
            return Err(e);
        }
        let mut read = script.read.clone();
        let wanted = request.locations.list();
        read.locations.retain(|l| wanted.contains(&l.location));
        if !request.materials {
            read.materials = None;
        }
        Ok(read)
    }

    fn drawing(
        &self,
        _: &solidedge_mcp::backend::DrawingSpec,
    ) -> Result<solidedge_mcp::backend::DrawingDone, BackendError> {
        none("modeling")
    }

    fn drives(
        &self,
        _: &DocumentRef,
        _: &solidedge_mcp::backend::drives::DrivesOptions,
    ) -> Result<solidedge_mcp::backend::drives::DrivesRead, BackendError> {
        none("se_drives")
    }

    fn status(&self) -> Result<AppStatus, BackendError> {
        none("the status")
    }

    fn documents(&self, _: ListOptions) -> Result<DocumentList, BackendError> {
        none("documents")
    }

    fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
        none("documents")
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
    ) -> Result<DocumentRead<PropertySetList>, BackendError> {
        none("property sets")
    }

    fn properties(
        &self,
        _: &DocumentRef,
        _: &str,
        _: Page,
    ) -> Result<DocumentRead<SetLookup>, BackendError> {
        none("properties")
    }

    fn variables(
        &self,
        _: &DocumentRef,
        _: &VariableQuery,
    ) -> Result<DocumentRead<VariableTable>, BackendError> {
        none("variables")
    }

    fn occurrences(
        &self,
        _: &DocumentRef,
        _: &OccurrenceOptions,
    ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
        none("occurrences")
    }

    fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
        none("the bill of materials")
    }

    fn selection(
        &self,
        _: &DocumentRef,
        _: Page,
    ) -> Result<DocumentRead<Selection>, BackendError> {
        none("the selection")
    }

    fn features(
        &self,
        _: &DocumentRef,
        _: Page,
    ) -> Result<DocumentRead<FeatureList>, BackendError> {
        none("features")
    }

    fn modeling_registry(&self) -> solidedge_mcp::backend::Registered {
        solidedge_mcp::backend::Registered::default()
    }

    fn variable_set(
        &self,
        _: &solidedge_mcp::backend::VariableSetSpec,
    ) -> Result<solidedge_mcp::backend::VariableSetDone, BackendError> {
        none("modeling")
    }

    fn part_new(&self) -> Result<solidedge_mcp::backend::NewPart, BackendError> {
        none("modeling")
    }

    fn sketch(
        &self,
        _: &solidedge_mcp::backend::SketchSpec,
    ) -> Result<solidedge_mcp::backend::SketchDone, BackendError> {
        none("modeling")
    }

    fn extrude(
        &self,
        _: &solidedge_mcp::backend::ExtrudeSpec,
    ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
        none("modeling")
    }

    fn revolve(
        &self,
        _: &solidedge_mcp::backend::RevolveSpec,
    ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
        none("modeling")
    }

    fn cut_extrude(
        &self,
        _: &solidedge_mcp::backend::CutExtrudeSpec,
    ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
        none("modeling")
    }

    fn cut_revolve(
        &self,
        _: &solidedge_mcp::backend::CutRevolveSpec,
    ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
        none("modeling")
    }

    fn view(
        &self,
        _: &solidedge_mcp::backend::ViewSpec,
    ) -> Result<solidedge_mcp::backend::ViewImage, BackendError> {
        none("modeling")
    }
}
