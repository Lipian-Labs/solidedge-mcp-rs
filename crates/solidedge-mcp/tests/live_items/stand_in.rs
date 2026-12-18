// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in [`Backend`] of `live_items.rs`: it plays the COM side of `se_items` (the
//! target's live type, kept handles, a collection of three items of two types) and records what
//! was sent. It runs the server's checks exactly where the COM backend does. Every name is
//! invented.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use solidedge_mcp::backend::generic::items::{
    Cell, ItemEntry, ItemsCheck, ItemsListing, ItemsOutcome, ItemsRefusal, ItemsSpec, ListedItem,
    ListedObject, PropertyCheck, plan_range,
};
use solidedge_mcp::backend::generic::{
    GenericTarget, GenericValue, HandlePlace, HandleText, MAX_KEPT_HANDLES, ObjectType,
};
use solidedge_mcp::backend::{
    self as b, Backend, BackendError, DialogInfo, DocumentRead, DocumentRef, GenericRefusal,
    ListOptions, Page,
};

/// The library of every invented type.
pub(crate) const DEMO: &str = "DemoLib";
/// The handle the `Lines` collection is kept under.
pub(crate) const LINES_HANDLE: &str = "obj-1-1-1-1";
/// The handle a `Faces` collection (its `Item` takes a number) is kept under.
pub(crate) const FACES_HANDLE: &str = "obj-1-1-2-1";
/// The slot after which listed items are kept.
const ITEM_SLOTS: usize = 10;
/// The slot after which the invented handles of [`StandIn::fill`] are kept.
const FILL_SLOTS: usize = 100;
/// The items of `Lines`: type, `Name`, `Length` (`None`: the read fails).
const ITEMS: [(&str, &str, Option<f64>); 3] =
    [("Line", "Line 1", Some(0.5)), ("Arc", "", Some(0.25)), ("Line", "Line 3", None)];
/// What a failed read says.
pub(crate) const FAILED_READ: &str = "Length raised an exception: invented failure (code 7)";

pub(crate) fn object(name: &str) -> ObjectType {
    ObjectType { name: name.to_owned(), library: DEMO.to_owned() }
}

pub(crate) fn handle(text: &str) -> HandleText {
    HandleText::parse(text).unwrap()
}

/// What the stand-in holds and what it was sent.
#[derive(Debug)]
pub(crate) struct Script {
    /// Kept handles and their types.
    pub(crate) kept: BTreeMap<String, ObjectType>,
    /// The members sent to "Solid Edge", after the checks passed (`Item` with its index).
    pub(crate) sent: Vec<String>,
}

impl Default for Script {
    fn default() -> Self {
        let kept = [(LINES_HANDLE, "Lines"), (FACES_HANDLE, "Faces")];
        let kept = kept.iter().map(|(h, t)| ((*h).to_owned(), object(t))).collect();
        Self { kept, sent: Vec::new() }
    }
}

/// A [`Backend`] that plays the COM side of `se_items`.
#[derive(Debug, Default)]
pub(crate) struct StandIn(pub(crate) Mutex<Script>);

impl StandIn {
    pub(crate) fn sent(&self) -> Vec<String> {
        self.0.lock().unwrap().sent.clone()
    }

    /// Keeps `more` invented handles besides the two collections.
    pub(crate) fn fill(&self, more: usize) {
        let mut s = self.0.lock().unwrap();
        for slot in 0..more {
            s.kept.insert(format!("obj-1-1-{}-1", FILL_SLOTS.saturating_add(slot)), object("Line"));
        }
    }

    fn send(&self, what: String) {
        self.0.lock().unwrap().sent.push(what);
    }

    fn kept(&self) -> usize {
        self.0.lock().unwrap().kept.len()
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

    /// The value of property `name` on item `index`.
    fn value(&self, index: usize, name: &str) -> Cell {
        self.send(name.to_owned());
        let (_, text, length) = ITEMS[index.saturating_sub(1)];
        match (name, length) {
            ("Name", _) => Cell::Value(GenericValue::Text(text.to_owned())),
            ("Length", Some(n)) => Cell::Value(GenericValue::Number(n)),
            _ => Cell::Failed(FAILED_READ.to_owned()),
        }
    }

    /// Item `index` with the properties `check` lets through for its type.
    fn item(&self, spec: &ItemsSpec, check: &dyn ItemsCheck, index: usize) -> ListedItem {
        self.send(format!("Item {index}"));
        let object_type = object(ITEMS[index.saturating_sub(1)].0);
        let cells = spec.properties.iter().map(|p| match check.property(&object_type, p) {
            PropertyCheck::Readable(name) => self.value(index, &name),
            PropertyCheck::NotOnType => Cell::NotOnType,
            PropertyCheck::IndexFailed(cause) => Cell::Failed(cause),
        });
        let cells = cells.collect();
        let handle = spec.keep.then(|| {
            let text = format!("obj-1-1-{}-1", ITEM_SLOTS.saturating_add(index));
            self.0.lock().unwrap().kept.insert(text.clone(), object_type.clone());
            handle(&text)
        });
        let object = ListedObject { object_type: Some(object_type), handle, cells };
        ListedItem { index, entry: ItemEntry::Object(object) }
    }

    fn list(
        &self,
        spec: &ItemsSpec,
        check: &dyn ItemsCheck,
    ) -> Result<ItemsListing, ItemsRefusal> {
        let room = MAX_KEPT_HANDLES.saturating_sub(self.kept());
        if spec.keep && spec.most() > room {
            return Err(ItemsRefusal::NoRoom { room, limit: spec.most() });
        }
        let collection = self.target_type(&spec.target)?;
        let members = check.collection(&collection)?;
        self.send(members.count.clone());
        let count = ITEMS.len();
        let range = plan_range(count, spec.start, spec.limit)?;
        let items = range.indices().map(|index| self.item(spec, check, index)).collect();
        Ok(ItemsListing { collection, count, range, items, stopped: None, kept: self.kept() })
    }
}

fn unsupported<T>() -> Result<T, BackendError> {
    Err(BackendError::Unsupported { what: "this read in the items stand-in".into() })
}

impl Backend for StandIn {
    fn generic_items(
        &self,
        spec: &ItemsSpec,
        check: &dyn ItemsCheck,
    ) -> Result<ItemsOutcome, BackendError> {
        Ok(match self.list(spec, check) {
            Ok(listing) => ItemsOutcome::Listed(listing),
            Err(refusal) => ItemsOutcome::Refused(refusal),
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
