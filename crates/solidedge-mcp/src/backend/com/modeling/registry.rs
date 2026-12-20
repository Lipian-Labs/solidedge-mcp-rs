// SPDX-License-Identifier: MIT OR Apache-2.0
//! The session registry: the documents `se_part_new` created or `se_open` opened, the
//! sketches `se_sketch` ended and the reference planes `se_plane` made, by id, with the only
//! handles kept past a call (see the module notes of `modeling`). Each document keeps its
//! kind, so a tool that needs a part refuses an opened assembly or draft.

use se_com::automation::{AutomationError, Handle};

use crate::backend::com::Automation;
use crate::backend::modeling::plane::{MadePlane, PlaneId};
use crate::backend::modeling::sweep::SectionSketch;
use crate::backend::modeling::{DocId, Needs, Registered, SketchId, kind_refusal};
use crate::backend::{BackendError, DocumentKind};

/// One registered sketch.
#[derive(Debug, Clone, Copy)]
pub(super) struct SketchEntry {
    pub(super) id: SketchId,
    pub(super) doc: DocId,
    pub(super) profile: Handle,
    pub(super) axis: Option<Handle>,
}

/// One registered reference plane.
#[derive(Debug, Clone, Copy)]
pub(super) struct PlaneEntry {
    pub(super) id: PlaneId,
    pub(super) doc: DocId,
    pub(super) handle: Handle,
    /// The base reference plane it is parallel to, 1 to 3; `None` for an angled plane, or a
    /// plane parallel to one.
    pub(super) base: Option<u8>,
}

/// One registered document.
#[derive(Debug, Clone, Copy)]
pub(in crate::backend::com) struct DocEntry {
    pub(in crate::backend::com) id: DocId,
    pub(in crate::backend::com) handle: Handle,
    pub(in crate::backend::com) kind: DocumentKind,
    /// Whether `se_open` registered it (else `se_part_new` created it).
    pub(in crate::backend::com) opened: bool,
}

/// The documents, sketches and planes the session created or opened, with their handles.
#[derive(Debug, Default)]
pub(in crate::backend::com) struct Registry {
    last_doc: u32,
    last_sketch: u32,
    last_plane: u32,
    docs: Vec<DocEntry>,
    sketches: Vec<SketchEntry>,
    planes: Vec<PlaneEntry>,
    /// How many drafts `se_drawing` added; no handle of them is kept.
    drafts: usize,
    /// The plane and loops of each registered sketch, for `se_sweep`'s section check.
    sections: Vec<SectionSketch>,
}

impl Registry {
    /// What it holds, as plain ids.
    pub(in crate::backend::com) fn view(&self) -> Registered {
        Registered {
            documents: self.docs.iter().map(|d| d.id).collect(),
            opened: self.docs.iter().filter(|d| d.opened).map(|d| (d.id, d.kind)).collect(),
            sketches: self.sketches.iter().map(|s| (s.id, s.doc, s.axis.is_some())).collect(),
        }
    }

    /// The plane and loops of each registered sketch.
    pub(in crate::backend::com) fn sections(&self) -> Vec<SectionSketch> {
        self.sections.clone()
    }

    /// Record the plane and loops of sketch `id`, registered just before.
    pub(super) fn note_section(&mut self, id: SketchId, plane: u8, loops: usize) {
        self.sections.push(SectionSketch { id, plane, loops });
    }

    /// How many documents it holds.
    pub(in crate::backend::com) fn document_count(&self) -> usize {
        self.docs.len()
    }

    /// How many sketches it holds.
    pub(super) fn sketch_count(&self) -> usize {
        self.sketches.len()
    }

    /// The planes `se_plane` made, as plain ids with their document and base plane.
    pub(in crate::backend::com) fn made_planes(&self) -> Vec<MadePlane> {
        let plain = |p: &PlaneEntry| MadePlane { id: p.id, document: p.doc, base: p.base };
        self.planes.iter().map(plain).collect()
    }

    /// How many planes it holds.
    pub(super) fn plane_count(&self) -> usize {
        self.planes.len()
    }

    /// Plane `id`, which must belong to document `doc`.
    pub(super) fn plane(&self, id: PlaneId, doc: DocId) -> Result<PlaneEntry, BackendError> {
        let entry = self.planes.iter().find(|p| p.id == id).copied().ok_or_else(|| {
            BackendError::NotFound {
                what: format!("plane {id} (only planes se_plane made in this session)"),
            }
        })?;
        if entry.doc != doc {
            return Err(BackendError::NotFound {
                what: format!("plane {id} in {doc} (it belongs to {})", entry.doc),
            });
        }
        Ok(entry)
    }

    /// Register a plane `se_plane` made under the next id; `base` is the base reference plane
    /// it is parallel to, `None` for none.
    pub(super) fn add_plane(&mut self, doc: DocId, handle: Handle, base: Option<u8>) -> PlaneId {
        self.last_plane = self.last_plane.saturating_add(1);
        let id = PlaneId(self.last_plane);
        self.planes.push(PlaneEntry { id, doc, handle, base });
        id
    }

    fn handles(&self) -> Vec<Handle> {
        let mut all: Vec<Handle> = self.docs.iter().map(|d| d.handle).collect();
        for s in &self.sketches {
            all.push(s.profile);
            all.extend(s.axis);
        }
        all.extend(self.planes.iter().map(|p| p.handle));
        all
    }

    /// The registered document `id`, of any kind, or why it cannot be named.
    pub(in crate::backend::com) fn entry(&self, id: DocId) -> Result<DocEntry, BackendError> {
        self.docs.iter().find(|d| d.id == id).copied().ok_or_else(|| BackendError::NotFound {
            what: format!(
                "document {id} (only documents se_part_new created or se_open opened in this \
                 session can be named; it may have been closed, or forgotten when the \
                 connection was lost)"
            ),
        })
    }

    /// The handle of document `id`, which must be of a kind `needs` takes, or why it cannot
    /// be named.
    pub(in crate::backend::com) fn doc(
        &self,
        id: DocId,
        needs: Needs,
    ) -> Result<Handle, BackendError> {
        let entry = self.entry(id)?;
        if !needs.accepts(entry.kind) {
            return Err(BackendError::Failed { cause: kind_refusal(id, entry.kind, needs) });
        }
        Ok(entry.handle)
    }

    /// The registered documents, in the order they were registered.
    pub(in crate::backend::com) fn entries(&self) -> Vec<DocEntry> {
        self.docs.clone()
    }

    /// Sketch `id`, which must belong to document `doc`.
    pub(super) fn sketch(&self, id: SketchId, doc: DocId) -> Result<SketchEntry, BackendError> {
        let entry = self.sketches.iter().find(|s| s.id == id).copied().ok_or_else(|| {
            BackendError::NotFound {
                what: format!("sketch {id} (only sketches se_sketch ended in this session)"),
            }
        })?;
        if entry.doc != doc {
            return Err(BackendError::NotFound {
                what: format!("sketch {id} in {doc} (it belongs to {})", entry.doc),
            });
        }
        Ok(entry)
    }

    /// Register a part `se_part_new` created under the next id.
    pub(super) fn add_doc(&mut self, handle: Handle) -> DocId {
        self.push_doc(handle, DocumentKind::Part, false)
    }

    /// Register a document `se_open` opened under the next id.
    pub(in crate::backend::com) fn add_opened(
        &mut self,
        handle: Handle,
        kind: DocumentKind,
    ) -> DocId {
        self.push_doc(handle, kind, true)
    }

    fn push_doc(&mut self, handle: Handle, kind: DocumentKind, opened: bool) -> DocId {
        self.last_doc = self.last_doc.saturating_add(1);
        let id = DocId(self.last_doc);
        self.docs.push(DocEntry { id, handle, kind, opened });
        id
    }

    /// Take document `id`, its sketches and its planes out of the registry, and give back
    /// their handles (the document's first) for the caller to release. Ids are never reused.
    pub(in crate::backend::com) fn remove_doc(&mut self, id: DocId) -> Vec<Handle> {
        let mut handles: Vec<Handle> =
            self.docs.iter().filter(|d| d.id == id).map(|d| d.handle).collect();
        self.docs.retain(|d| d.id != id);
        let gone: Vec<SketchId> =
            self.sketches.iter().filter(|s| s.doc == id).map(|s| s.id).collect();
        for s in self.sketches.iter().filter(|s| s.doc == id) {
            handles.push(s.profile);
            handles.extend(s.axis);
        }
        self.sketches.retain(|s| s.doc != id);
        self.sections.retain(|s| !gone.contains(&s.id));
        handles.extend(self.planes.iter().filter(|p| p.doc == id).map(|p| p.handle));
        self.planes.retain(|p| p.doc != id);
        handles
    }

    /// How many drafts `se_drawing` added.
    pub(in crate::backend::com) fn draft_count(&self) -> usize {
        self.drafts
    }

    /// Count one more draft.
    pub(in crate::backend::com) fn add_draft(&mut self) {
        self.drafts = self.drafts.saturating_add(1);
    }

    /// Register an ended sketch under the next id.
    pub(super) fn add_sketch(
        &mut self,
        doc: DocId,
        profile: Handle,
        axis: Option<Handle>,
    ) -> SketchId {
        self.last_sketch = self.last_sketch.saturating_add(1);
        let id = SketchId(self.last_sketch);
        self.sketches.push(SketchEntry { id, doc, profile, axis });
        id
    }
}

/// Forget every registered object, releasing its handle (a handle the worker still refuses
/// goes to `leftover`; a stale one counts as released). Ids are never reused.
pub(in crate::backend::com) fn forget_all<A: Automation>(
    auto: &A,
    registry: &mut Registry,
    leftover: &mut Vec<Handle>,
) {
    for handle in registry.handles() {
        match auto.release(handle) {
            Ok(()) | Err(AutomationError::StaleHandle { .. }) => {}
            Err(_) => leftover.push(handle),
        }
    }
    registry.docs.clear();
    registry.sketches.clear();
    registry.planes.clear();
    registry.sections.clear();
    registry.drafts = 0;
}
