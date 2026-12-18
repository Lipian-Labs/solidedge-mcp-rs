// SPDX-License-Identifier: MIT OR Apache-2.0
//! The session registry: the documents `se_part_new` created and the sketches `se_sketch`
//! ended, by id, with the only handles kept past a call (see the module notes of `modeling`).

use se_com::automation::{AutomationError, Handle};

use crate::backend::BackendError;
use crate::backend::com::Automation;
use crate::backend::modeling::sweep::SectionSketch;
use crate::backend::modeling::{DocId, Registered, SketchId};

/// One registered sketch.
#[derive(Debug, Clone, Copy)]
pub(super) struct SketchEntry {
    pub(super) id: SketchId,
    pub(super) doc: DocId,
    pub(super) profile: Handle,
    pub(super) axis: Option<Handle>,
}

/// The documents and sketches the modeling tools created, with their handles.
#[derive(Debug, Default)]
pub(in crate::backend::com) struct Registry {
    last_doc: u32,
    last_sketch: u32,
    docs: Vec<(DocId, Handle)>,
    sketches: Vec<SketchEntry>,
    /// How many drafts `se_drawing` added; no handle of them is kept.
    drafts: usize,
    /// The plane and loops of each registered sketch, for `se_sweep`'s section check.
    sections: Vec<SectionSketch>,
}

impl Registry {
    /// What it holds, as plain ids.
    pub(in crate::backend::com) fn view(&self) -> Registered {
        Registered {
            documents: self.docs.iter().map(|(id, _)| *id).collect(),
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
    pub(super) fn document_count(&self) -> usize {
        self.docs.len()
    }

    /// How many sketches it holds.
    pub(super) fn sketch_count(&self) -> usize {
        self.sketches.len()
    }

    fn handles(&self) -> Vec<Handle> {
        let mut all: Vec<Handle> = self.docs.iter().map(|(_, h)| *h).collect();
        for s in &self.sketches {
            all.push(s.profile);
            all.extend(s.axis);
        }
        all
    }

    /// The handle of document `id`, or why it cannot be named.
    pub(in crate::backend::com) fn doc(&self, id: DocId) -> Result<Handle, BackendError> {
        self.docs.iter().find(|(d, _)| *d == id).map(|(_, h)| *h).ok_or_else(|| {
            BackendError::NotFound {
                what: format!(
                    "document {id} (only documents se_part_new created in this session can be \
                     named; it may have been forgotten when the connection was lost)"
                ),
            }
        })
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

    /// Register a new document under the next id.
    pub(super) fn add_doc(&mut self, handle: Handle) -> DocId {
        self.last_doc = self.last_doc.saturating_add(1);
        let id = DocId(self.last_doc);
        self.docs.push((id, handle));
        id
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
    registry.sections.clear();
    registry.drafts = 0;
}
