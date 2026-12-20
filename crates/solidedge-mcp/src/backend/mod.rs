// SPDX-License-Identifier: MIT OR Apache-2.0
//! The narrow interface between the live MCP tools and Solid Edge: [`Backend`].
//!
//! The tools never touch COM. They ask a [`Backend`] for plain, owned Rust data ([`AppStatus`],
//! [`DocumentList`], [`DocumentInfo`]) and get one typed error, [`BackendError`], whose
//! [`ErrorKind`] is a small, stable set (not running, busy, timeout, disconnected, not found,
//! unsupported, failed). Nothing in the trait borrows from COM or holds an object between calls,
//! so a second backend (the C# add-in over a named pipe, phase 5) can implement it as is, and
//! later tools extend it with more methods of the same shape (properties, variables,
//! occurrences, features, generic get/call with handles).
//!
//! [`ComBackend`] implements it over `se_com::automation::Session`: the session is created on
//! the first call (never when the server starts, so the lookup tools work with no Solid Edge),
//! lives as long as the server, and every object handle a call obtains is released before the
//! call returns, except the modeling registry's and the objects `se_get` and `se_call` keep
//! ([`generic`]). Tests implement the trait with scripted answers.
//!
//! A field that Solid Edge does not answer (a missing member, an exception, a value of an
//! unexpected type) is `None`, shown as "unknown"; only errors that concern the whole
//! connection (not running, busy, timeout, disconnected) fail a call.

mod com;

use std::ffi::OsStr;
use std::fmt;
use std::time::Duration;

pub use com::ComBackend;

pub mod constraints;
pub mod data_files;
mod document_ref;
pub mod drawing;
pub mod drives;
pub mod export;
pub mod features;
pub mod file_path;
pub mod formula;
pub mod generic;
pub mod lifecycle;
pub mod links;
pub mod modeling;
pub mod occurrences;
pub mod properties;
pub mod selection;
pub mod variable_set;
pub mod variables;
pub mod view;
pub use document_ref::DocumentRef;
pub use drawing::{
    Background, DimensionsDone, DrawingDone, DrawingSpec, Placement, SheetSize, ViewDone, ViewKind,
};
pub use export::{ExportFormat, ExportSpec, Exported};
pub use features::{
    FEATURE_KINDS, FeatureInfo, FeatureList, FeatureStatus, ModelingMode, reads_features,
};
pub use generic::items::{ItemsCheck, ItemsOutcome, ItemsSpec};
pub use generic::{
    GenericOutcome, GenericRefusal, GenericRequest, MemberCheck, ReleaseOutcome, ReleaseRequest,
    SetCheck, SetOutcome, SetRequest,
};
pub use lifecycle::{
    CloseSpec, Closed, DocumentRefusal, OpenSpec, Opened, Outcome, SaveSpec, Saved,
};
pub use links::{LinkTree, LinksRequest, RepointDone, RepointSpec};
pub use modeling::hole::{
    Chamfer, ClassName, CutDiameter, DepthTo, Deviations, DiameterAt, Fit, FitRead, HoleDone,
    HoleExtent, HoleKind, HoleMade, HoleOptions, HoleShape, HoleSpec, Located, PipeRead, Taper,
    TaperBy, Thread, ThreadDepth, ThreadFamily, ThreadRead, Tolerance, Tolerances,
};
pub use modeling::plane::{
    MadePlane, PlaneDone, PlaneId, PlaneParent, PlanePlacement, PlaneSite, PlaneSpec, SketchFrame,
};
pub use modeling::suppress::{
    FeatureState, SuppressChange, SuppressDone, SuppressRefusal, SuppressResult, SuppressSpec,
    Troubled,
};
pub use modeling::sweep::{PathInput, PathJoint, SectionSketch, SweepDone, SweepSpec};
pub use modeling::{
    CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec, DocId, Element, Extent, ExtrudeSpec,
    FeatureDone, Leftover, Needs, NewPart, Point, Registered, RevolveSpec, Side, SketchDone,
    SketchId, SketchSpec, Units,
};
pub use occurrences::{
    ASSEMBLY_KINDS, Bom, BomLevels, BomOptions, BomRow, BomTally, MAX_BOM_LEVELS, OccurrenceInfo,
    OccurrenceOptions, OccurrenceTree, ReadStats, Suppressed, SuppressedComponent, file_name,
    reads_occurrences,
};
pub use properties::{
    DocumentHeader, DocumentRead, FieldValue, Page, PropertyInfo, PropertyList, PropertySetInfo,
    PropertySetList, SetLookup, Text,
};
pub use selection::{SelectedItem, Selection, reads_selection, type_word};
pub use variable_set::{VariableSetDone, VariableSetSpec};
pub use variables::{FilterScan, VariableInfo, VariableKind, VariableQuery, VariableTable};
pub use view::{NamedView, ViewImage, ViewSpec};

use crate::paths::Env;

/// The variable that sets the timeout of each call to Solid Edge, in milliseconds.
pub const TIMEOUT_ENV: &str = "SE_MCP_TIMEOUT_MS";
/// The timeout of each call to Solid Edge when [`TIMEOUT_ENV`] is unset.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// The shortest timeout [`TIMEOUT_ENV`] may set; smaller values are raised to it.
pub const MIN_TIMEOUT: Duration = Duration::from_millis(100);
/// The longest timeout [`TIMEOUT_ENV`] may set; larger values are lowered to it.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// The timeout for a value of [`TIMEOUT_ENV`] (`None`: unset), and a warning when the value was
/// not a number of milliseconds or was outside [`MIN_TIMEOUT`]..=[`MAX_TIMEOUT`].
#[must_use]
pub fn parse_timeout(value: Option<&OsStr>) -> (Duration, Option<String>) {
    let Some(raw) = value else {
        return (DEFAULT_TIMEOUT, None);
    };
    let text = raw.to_str().map(str::trim);
    if text == Some("") {
        return (DEFAULT_TIMEOUT, None);
    }
    let shown: String = raw.to_string_lossy().chars().take(40).collect();
    let Some(ms) = text.and_then(|t| t.parse::<u64>().ok()) else {
        return (
            DEFAULT_TIMEOUT,
            Some(format!(
                "{TIMEOUT_ENV}=\"{shown}\" is not a number of milliseconds; using {} ms",
                DEFAULT_TIMEOUT.as_millis()
            )),
        );
    };
    let asked = Duration::from_millis(ms);
    let used = asked.clamp(MIN_TIMEOUT, MAX_TIMEOUT);
    if used == asked {
        (used, None)
    } else {
        (
            used,
            Some(format!(
                "{TIMEOUT_ENV}={ms} is outside {} to {} ms; using {} ms",
                MIN_TIMEOUT.as_millis(),
                MAX_TIMEOUT.as_millis(),
                used.as_millis()
            )),
        )
    }
}

/// The timeout the environment sets, and the warning of [`parse_timeout`].
#[must_use]
pub fn timeout_from_env(env: &dyn Env) -> (Duration, Option<String>) {
    parse_timeout(env.var(TIMEOUT_ENV).as_deref())
}

/// What kind of failure a [`BackendError`] is. The set is stable: tools and later backends
/// rely on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Solid Edge is not running (or not installed); the user has to start it.
    NotRunning,
    /// Solid Edge, or the connection to it, is still busy with an earlier call.
    Busy,
    /// Solid Edge did not answer within the timeout.
    Timeout,
    /// Solid Edge went away during the call; the next call attaches again.
    Disconnected,
    /// The thing asked for does not exist.
    NotFound,
    /// Solid Edge does not offer something the call needs.
    Unsupported,
    /// Anything else, with its cause.
    Failed,
}

/// Why a backend call failed. Every variant renders as a human sentence ([`fmt::Display`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// Solid Edge is not running, or not registered on this machine (`detail` says which).
    NotRunning {
        /// What was found, e.g. "no running Solid Edge to attach to".
        detail: String,
    },
    /// Solid Edge or the connection is busy with an earlier call that has not returned.
    Busy {
        /// What it is busy with.
        detail: String,
    },
    /// Solid Edge did not answer `what` within `waited`.
    Timeout {
        /// What was asked.
        what: String,
        /// How long the call waited.
        waited: Duration,
    },
    /// Solid Edge went away during the call.
    Disconnected {
        /// What showed it.
        detail: String,
    },
    /// The thing asked for does not exist.
    NotFound {
        /// What was looked for.
        what: String,
    },
    /// Solid Edge does not offer something the call needs.
    Unsupported {
        /// What is missing.
        what: String,
    },
    /// Anything else.
    Failed {
        /// The cause, as one sentence.
        cause: String,
    },
}

impl BackendError {
    /// The kind of failure.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::NotRunning { .. } => ErrorKind::NotRunning,
            Self::Busy { .. } => ErrorKind::Busy,
            Self::Timeout { .. } => ErrorKind::Timeout,
            Self::Disconnected { .. } => ErrorKind::Disconnected,
            Self::NotFound { .. } => ErrorKind::NotFound,
            Self::Unsupported { .. } => ErrorKind::Unsupported,
            Self::Failed { .. } => ErrorKind::Failed,
        }
    }

    /// Whether Solid Edge did not take or finish the call in time (busy or timeout): then
    /// [`Backend::dialog`] may tell why.
    #[must_use]
    pub fn is_unresponsive(&self) -> bool {
        matches!(self.kind(), ErrorKind::Busy | ErrorKind::Timeout)
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRunning { detail } => write!(
                f,
                "Solid Edge is not running ({detail}). Start Solid Edge, then try again; this \
                 server never starts it."
            ),
            Self::Busy { detail } => write!(f, "Solid Edge is busy ({detail})."),
            Self::Timeout { what, waited } => write!(
                f,
                "Solid Edge did not answer {what} within {} ms ({TIMEOUT_ENV}).",
                waited.as_millis()
            ),
            Self::Disconnected { detail } => write!(
                f,
                "The connection to Solid Edge was lost ({detail}); it may have closed. The \
                 next call attaches again if it is running."
            ),
            Self::NotFound { what } => write!(f, "Not found: {what}."),
            Self::Unsupported { what } => {
                write!(f, "Solid Edge does not offer what this needs: {what}.")
            }
            Self::Failed { cause } => write!(f, "The call to Solid Edge failed: {cause}."),
        }
    }
}

impl std::error::Error for BackendError {}

/// The kind of a document, from Solid Edge's document type number. The numbers are those of
/// the installed type libraries' document type enumeration; any other number is kept as
/// [`DocumentKind::Other`] and shown raw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentKind {
    /// 1.
    Part,
    /// 2.
    Draft,
    /// 3.
    Assembly,
    /// 4.
    SheetMetal,
    /// 5: the type library's own "unknown" value.
    Unspecified,
    /// 6.
    Weldment,
    /// 7.
    WeldmentAssembly,
    /// 8.
    SynchronousPart,
    /// 9.
    SynchronousSheetMetal,
    /// 10.
    SynchronousAssembly,
    /// 11.
    AssemblyViewer,
    /// 12.
    PartViewer,
    /// 13.
    DraftViewer,
    /// Any other number.
    Other(i64),
}

impl DocumentKind {
    /// The kind for a document type number.
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            1 => Self::Part,
            2 => Self::Draft,
            3 => Self::Assembly,
            4 => Self::SheetMetal,
            5 => Self::Unspecified,
            6 => Self::Weldment,
            7 => Self::WeldmentAssembly,
            8 => Self::SynchronousPart,
            9 => Self::SynchronousSheetMetal,
            10 => Self::SynchronousAssembly,
            11 => Self::AssemblyViewer,
            12 => Self::PartViewer,
            13 => Self::DraftViewer,
            other => Self::Other(other),
        }
    }

    /// The kind in words: "part", "sheet metal", ..., or "type 42" for an unmapped number.
    #[must_use]
    pub fn label(self) -> String {
        let word = match self {
            Self::Part => "part",
            Self::Draft => "draft",
            Self::Assembly => "assembly",
            Self::SheetMetal => "sheet metal",
            Self::Unspecified => "unspecified type",
            Self::Weldment => "weldment",
            Self::WeldmentAssembly => "weldment assembly",
            Self::SynchronousPart => "synchronous part",
            Self::SynchronousSheetMetal => "synchronous sheet metal",
            Self::SynchronousAssembly => "synchronous assembly",
            Self::AssemblyViewer => "assembly viewer",
            Self::PartViewer => "part viewer",
            Self::DraftViewer => "draft viewer",
            Self::Other(n) => return format!("type {n}"),
        };
        word.to_owned()
    }
}

/// The active document as [`AppStatus`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveDocument {
    /// No document is open, or none is active.
    None,
    /// Solid Edge did not say.
    Unknown,
    /// The active document.
    Some {
        /// Its name, when known.
        name: Option<String>,
        /// Its kind, when known.
        kind: Option<DocumentKind>,
    },
}

/// What Solid Edge's main window is doing, from a probe that does not wait for a running call.
/// Strings come from another program: show them escaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogInfo {
    /// The main window is enabled and responding: no modal dialog.
    None,
    /// The main window is disabled behind this dialog.
    Modal {
        /// The dialog's title (possibly cut; see `title_cut`).
        title: String,
        /// Whether the probe cut the title.
        title_cut: bool,
        /// The dialog's window class name.
        class: String,
    },
    /// The main window is disabled, but no dialog of it was found.
    Disabled,
    /// The main window is not responding.
    Hung,
    /// The probe cannot tell.
    Unknown {
        /// Why not, as a phrase.
        reason: String,
    },
}

/// The state of the running Solid Edge. `None` fields are unknown: Solid Edge did not answer
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppStatus {
    /// The application's name.
    pub name: Option<String>,
    /// The application's version string.
    pub version: Option<String>,
    /// Whether its window is visible.
    pub visible: Option<bool>,
    /// The number of open documents.
    pub document_count: Option<usize>,
    /// The active document; its name and type are read from the same document object.
    pub active: ActiveDocument,
    /// Whether a dialog holds the main window, probed after the reads.
    pub dialog: DialogInfo,
}

/// One open document. `None` fields are unknown (or, for `full_path`, not asked for).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentInfo {
    /// Its name (the file name, or the title of a document never saved).
    pub name: Option<String>,
    /// Its kind.
    pub kind: Option<DocumentKind>,
    /// Whether it has changes not saved yet.
    pub modified: Option<bool>,
    /// Whether it was opened read-only.
    pub read_only: Option<bool>,
    /// Whether it is the active document; `None` when that cannot be proven (see
    /// [`Backend::documents`]).
    pub active: Option<bool>,
    /// Its full path; `Some("")` for a document never saved.
    pub full_path: Option<String>,
}

/// What [`Backend::documents`] reads: the window `offset..offset + limit` of the documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListOptions {
    /// The first document to read, 0-based.
    pub offset: usize,
    /// The most documents to read; the rest are only counted.
    pub limit: usize,
    /// Whether to return each document's full path.
    pub with_paths: bool,
}

/// A window of the open documents, in Solid Edge's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentList {
    /// How many documents are open.
    pub total: usize,
    /// The 0-based position of `items[0]` among them.
    pub offset: usize,
    /// The documents read, from `offset` on.
    pub items: Vec<DocumentInfo>,
    /// How many of `items` could not be read at all (their fields are all unknown).
    pub unreadable: usize,
}

impl DocumentList {
    /// Whether `items` holds every open document, each read: only then does a search of the
    /// list see them all.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.offset == 0 && self.items.len() == self.total && self.unreadable == 0
    }
}

/// What the live tools need from Solid Edge. Object safe, `Send + Sync`; every method takes and
/// returns owned data and keeps nothing open between calls. Calls block (up to the backend's
/// timeout per round trip); the server runs them off its async runtime thread, one at a time.
pub trait Backend: Send + Sync + fmt::Debug {
    /// The application's state. [`ErrorKind::NotRunning`] when Solid Edge is not running.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] that concerns the whole connection; unanswered fields are `None`.
    fn status(&self) -> Result<AppStatus, BackendError>;

    /// The window `options.offset..options.offset + options.limit` of the open documents and
    /// their total, with full paths when `options.with_paths`. A document is marked active only
    /// when that is proven: by equal full paths, or, for documents never saved, by a name no
    /// other open document could share; otherwise its `active` is `None`.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`]; [`ErrorKind::Unsupported`] when the document count cannot be read.
    fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError>;

    /// The active document with its full path, `None` when no document is active.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`].
    fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError>;

    /// What Solid Edge's main window is doing. Must answer at once, also while another call of
    /// this backend is stuck: it explains such calls.
    fn dialog(&self) -> DialogInfo;

    /// The timeout of one call to Solid Edge; the server bounds how long a request waits for
    /// its turn with it.
    fn call_timeout(&self) -> Duration;

    /// The window `page` of the property sets of `document`, each with its name and number of
    /// properties, and how many sets there are. [`DocumentRead::WrongKind`] for a document
    /// [`properties::reads_properties`] refuses.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`]; [`ErrorKind::NotFound`] when the document at the listed position
    /// of a [`DocumentRef::At`] is gone or is no longer the listed one,
    /// [`ErrorKind::Unsupported`] when the document has no readable property sets.
    fn property_sets(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<PropertySetList>, BackendError>;

    /// The property set of `document` named `set` (whole, ignoring case; at most
    /// [`properties::MAX_SETS_SEARCHED`] sets are searched) with the window `page` of its
    /// properties: name and value.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`].
    fn properties(
        &self,
        document: &DocumentRef,
        set: &str,
        page: Page,
    ) -> Result<DocumentRead<SetLookup>, BackendError>;

    /// A window of the variable table of `document` (variables and dimensions), filtered by
    /// name when `query.filter` is set. [`DocumentRead::WrongKind`] for a document
    /// [`variables::reads_variables`] refuses.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`]; [`ErrorKind::Unsupported`] when the document has no
    /// readable variable table.
    fn variables(
        &self,
        document: &DocumentRef,
        query: &VariableQuery,
    ) -> Result<DocumentRead<VariableTable>, BackendError>;

    /// The occurrence tree of the assembly `document`, depth-first from `options.from`, at
    /// most `options.depth` levels and `options.max_occurrences` occurrences read.
    /// [`DocumentRead::WrongKind`] for a document [`occurrences::reads_occurrences`] refuses,
    /// after reading only its identity and kind.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`]; [`ErrorKind::NotFound`] also when `options.from` names
    /// no occurrence.
    fn occurrences(
        &self,
        document: &DocumentRef,
        options: &OccurrenceOptions,
    ) -> Result<DocumentRead<OccurrenceTree>, BackendError>;

    /// The bill of materials of the assembly `document`: one row per distinct file with its
    /// total quantity, reading at most `options.max_occurrences` occurrences.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`].
    fn bom(
        &self,
        document: &DocumentRef,
        options: &BomOptions,
    ) -> Result<DocumentRead<Bom>, BackendError>;

    /// The window `page` of what is selected in `document`, by position in the selection:
    /// each object's type number and name, and how many objects are selected.
    /// [`DocumentRead::WrongKind`] for a document [`selection::reads_selection`] refuses.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`]; [`ErrorKind::Unsupported`] when the document offers no
    /// readable selection.
    fn selection(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<Selection>, BackendError>;

    /// The window `page` of the feature list of the part or sheet metal `document`, in tree
    /// order: each feature's name, type number, status, suppression and modeling mode.
    /// [`DocumentRead::WrongKind`] for a document [`features::reads_features`] refuses, after
    /// reading only its identity and kind.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`]; [`ErrorKind::Unsupported`] when the document offers no
    /// readable feature list.
    fn features(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<FeatureList>, BackendError>;

    /// The documents and sketches the modeling tools created in this session, by id. Answers
    /// at once, without Solid Edge (dry runs check ids with it).
    fn modeling_registry(&self) -> Registered;

    /// Add a variable to a registered document, or edit a variable or named dimension of it,
    /// as `spec` says; a formula that would close a loop is refused before anything is sent.
    /// Then the entry, what follows it directly, the body volume and the feature statuses
    /// are re-read and the window framed.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]. A refusal of the change itself is not an error: it is in
    /// [`VariableSetDone::outcome`].
    fn variable_set(&self, spec: &VariableSetSpec) -> Result<VariableSetDone, BackendError>;

    /// Create a new part document (ordered: a document that starts synchronous is switched)
    /// and register it. `full` mode only.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`]; [`ErrorKind::Failed`] with the member and Solid Edge's own
    /// description when it refuses.
    fn part_new(&self) -> Result<NewPart, BackendError>;

    /// Create a profile on a base reference plane of a registered document with the checked
    /// geometry of `spec`, tie its joints, set its axis when given, end it with closed-profile
    /// validation and, when that passes, register it.
    ///
    /// # Errors
    ///
    /// As [`Backend::part_new`]; [`ErrorKind::NotFound`] for an id not registered.
    fn sketch(&self, spec: &SketchSpec) -> Result<SketchDone, BackendError>;

    /// An extruded protrusion (a distance, through all, through next, or from and to) from a
    /// registered sketch, then the feature list re-read. A through-all, through-next or from/to
    /// one that failed is deleted again and is an error.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::NotFound`] also when the part has no body yet and
    /// the extent is not a distance, or a plane of a from/to extent is not registered for the
    /// document.
    fn extrude(&self, spec: &ExtrudeSpec) -> Result<FeatureDone, BackendError>;

    /// A finite revolved protrusion from a registered sketch with an axis, then the feature
    /// list re-read.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`].
    fn revolve(&self, spec: &RevolveSpec) -> Result<FeatureDone, BackendError>;

    /// An extruded cutout (finite, through all, through next, or from and to) from a registered
    /// sketch into the part's body, with the body's volume read before and after. A finite cut
    /// that misses is still added; a through-all, through-next or from/to one that failed is
    /// deleted again and is an error.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::NotFound`] also when the part has no body yet, or a
    /// plane of a from/to extent is not registered for the document.
    fn cut_extrude(&self, spec: &CutExtrudeSpec) -> Result<CutDone, BackendError>;

    /// A finite revolved cutout from a registered sketch with an axis, as
    /// [`Backend::cut_extrude`].
    ///
    /// # Errors
    ///
    /// As [`Backend::cut_extrude`].
    fn cut_revolve(&self, spec: &CutRevolveSpec) -> Result<CutDone, BackendError>;

    /// Place hole features of one kind at the centres of `spec` on a base reference plane of
    /// a registered part: one feature per centre, each located by two driving dimensions from
    /// the base axes, with the body's volume read before the call and after every hole. A hole
    /// that removes nothing (Solid Edge adds it with a failed status) is deleted again and
    /// ends the call with an error; the holes added before it stay. The default answers that
    /// this backend cannot place holes.
    ///
    /// # Errors
    ///
    /// As [`Backend::cut_extrude`]; [`ErrorKind::Failed`] also for hole data that does not
    /// hold what was asked and for a hole that removed nothing.
    fn hole(&self, _spec: &HoleSpec) -> Result<HoleDone, BackendError> {
        Err(BackendError::Unsupported { what: "placing holes".to_owned() })
    }

    /// Suppress a feature of a registered part or bring it back, through the feature's
    /// suppress variable: by hand (the value 1 or 0), with a formula that gives 1 or 0, or by
    /// removing the formula. A state by hand for a variable that has a formula, a formula that
    /// would close a loop and a new name another entry has are refused before anything is
    /// sent. Then the feature, the variable, the entries its formula uses, the body volume and
    /// the feature statuses are re-read and the window framed. The default answers that this
    /// backend cannot suppress features.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::NotFound`] also for a feature the part's model
    /// does not have. A refusal of the change itself is not an error: it is in
    /// [`SuppressDone::outcome`].
    fn feature_suppress(&self, _spec: &SuppressSpec) -> Result<SuppressDone, BackendError> {
        Err(BackendError::Unsupported { what: "suppressing features".to_owned() })
    }

    /// The plane and the number of loops of each sketch `se_sketch` ended in this session,
    /// for `se_sweep`'s check of its section. Answers at once, without Solid Edge, as
    /// [`Backend::modeling_registry`] does. The default knows none.
    fn section_sketches(&self) -> Vec<SectionSketch> {
        Vec::new()
    }

    /// Sweep a registered section sketch along the open path of `spec`, which is drawn as a
    /// new profile with its joints tied, then re-read the feature list and the body. A sweep
    /// that makes no body (Solid Edge adds it with a failed status) is deleted again with the
    /// path's profile and ends the call with an error. The default answers that this backend
    /// cannot sweep.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::Failed`] also for a path Solid Edge does not take
    /// and for a sweep that made no body.
    fn sweep(&self, _spec: &SweepSpec) -> Result<SweepDone, BackendError> {
        Err(BackendError::Unsupported { what: "sweeping".to_owned() })
    }

    /// The reference planes `se_plane` made in this session, each with its document and the
    /// base plane it is parallel to (none for an angled plane), for the checks of `se_plane`
    /// and `se_sketch`. Answers at once, without Solid Edge, as [`Backend::modeling_registry`]
    /// does. The default knows none.
    fn made_planes(&self) -> Vec<MadePlane> {
        Vec::new()
    }

    /// Add a reference plane to a registered part, parallel to a base plane or to a plane
    /// this made before, at the offset of `spec`, or at its angle to one about the line where
    /// it meets the pivot plane; read it back (an angled plane with its normal), name it when
    /// asked, and register it. A plane that does not read back as a real one (global, with an
    /// OK status) is deleted again and gets no id. The default answers that this backend
    /// cannot add reference planes.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]. An error after the add says that the plane is in the document.
    fn plane(&self, _spec: &PlaneSpec) -> Result<PlaneDone, BackendError> {
        Err(BackendError::Unsupported { what: "adding reference planes".to_owned() })
    }

    /// Show a registered document from the named view of `spec`, fit the model in its window,
    /// and return the window as a PNG picture. Changes what the window shows, never the model.
    /// The picture passes through a temporary file that is deleted before this returns.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::Failed`] also when the view or the fit is refused
    /// or the saved file is missing, too large or not a PNG file.
    fn view(&self, spec: &ViewSpec) -> Result<ViewImage, BackendError>;

    /// Add a new draft document with the front, top, right and isometric views of a
    /// registered part, on the sheet and at the scale of `spec` (the largest standard scale
    /// that fits when none is given), retrieve the model's dimensions into the flat views when
    /// asked, return a PNG picture of the sheet and write a PDF copy when asked. The draft is
    /// never saved or closed; no handle of it is kept.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::NotFound`] also when the part has no body yet. An
    /// error after the draft was added says that it was added and is still open.
    fn drawing(&self, spec: &DrawingSpec) -> Result<DrawingDone, BackendError>;

    /// What drives what among the variables and dimensions of every open document: the
    /// variable table of each (`document` first, the active one for [`DocumentRef::Active`]),
    /// each entry's name, system name, formula, value and units type, and the top-level
    /// occurrences of assemblies whose formulas link to other files; within the caps of
    /// `options`. Opens, activates and changes nothing. A document that goes away while it is
    /// read is marked [`drives::TableState::Gone`] and the read goes on.
    ///
    /// # Errors
    ///
    /// As [`Backend::property_sets`] for `document`; any error that concerns the whole
    /// connection; [`ErrorKind::Unsupported`] when the documents cannot be counted.
    fn drives(
        &self,
        document: &DocumentRef,
        options: &drives::DrivesOptions,
    ) -> Result<drives::DrivesRead, BackendError>;

    /// The links between Solid Edge files on disk below `request.file`, read through Design
    /// Manager without opening anything in Solid Edge: depth first, at most `request.depth`
    /// levels, `request.max_files` files and `request.max_time`, each file walked once.
    /// Changes nothing on disk. The default answers that this backend cannot read links.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`]; [`ErrorKind::Unsupported`] when Design Manager is not installed.
    fn links(&self, _request: &LinksRequest) -> Result<LinkTree, BackendError> {
        Err(BackendError::Unsupported { what: "reading links between files".to_owned() })
    }

    /// Repoint the direct links of `spec.file` as `spec.changes` say, through Design Manager,
    /// after matching them to the file's links; with `spec.apply` false only the plan. Each
    /// change is written into the file at once (there is no undo) and re-read; the first that
    /// fails stops the rest. The paths of `spec` were checked before. The default answers that
    /// this backend cannot change links.
    ///
    /// # Errors
    ///
    /// As [`Backend::links`]. A refusal of the changes, or a change that failed partway, is not
    /// an error: it is in [`RepointDone::outcome`].
    fn links_repoint(&self, _spec: &RepointSpec) -> Result<RepointDone, BackendError> {
        Err(BackendError::Unsupported { what: "changing links between files".to_owned() })
    }

    /// `se_get` or `se_call`: resolve `request.target` (a handle only when a generic call kept
    /// it), read its live type identity, run `check` on it, and only when that passes send the
    /// get or call; objects in the answer are kept, at most [`generic::MAX_KEPT_HANDLES`] in
    /// all. A refusal, before anything is sent or by Solid Edge for the member or its
    /// arguments, is [`GenericOutcome::Refused`]. The default answers that this backend has no
    /// generic calls.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] that concerns the connection; [`ErrorKind::Failed`] for an
    /// exception Solid Edge raised in the member.
    fn generic(
        &self,
        _request: &GenericRequest,
        _check: MemberCheck<'_>,
    ) -> Result<GenericOutcome, BackendError> {
        Err(BackendError::Unsupported { what: "generic get and call".to_owned() })
    }

    /// `se_items`: resolve `spec.target` as [`Backend::generic`] does, run `check` on its live
    /// type, read `Count` and list the range of items, each item's type and the properties
    /// `check` lets through for that type. Items are released after they are read, unless
    /// `spec.keep`, which keeps each one under the generic tools' cap (refused before anything
    /// is sent when `spec.limit` does not fit). A failure that concerns the connection while
    /// the items are read ends the listing with the items read so far. The default answers
    /// that this backend cannot list collections.
    ///
    /// # Errors
    ///
    /// As [`Backend::generic`], before the first item is read.
    fn generic_items(
        &self,
        _spec: &ItemsSpec,
        _check: &dyn ItemsCheck,
    ) -> Result<ItemsOutcome, BackendError> {
        Err(BackendError::Unsupported { what: "listing collections".to_owned() })
    }

    /// `se_open`: open the file of `spec` in Solid Edge and register the document, after
    /// reading every open document's path; a file this session registered already answers its
    /// id, one open otherwise is refused. Afterwards the document's full path and the document
    /// count are checked; a document that fails them is not registered. The default answers
    /// that this backend cannot open documents.
    ///
    /// # Errors
    ///
    /// As [`Backend::part_new`]. A refusal is not an error: it is the [`Outcome`]'s.
    fn document_open(&self, _spec: &OpenSpec) -> Result<Outcome<Opened>, BackendError> {
        Err(BackendError::Unsupported { what: "opening documents".to_owned() })
    }

    /// `se_save`: save a registered document to its own file, or as the new file of `spec`
    /// (checked again right before), then re-read `Dirty` and `FullName` and look at the file.
    /// The default answers that this backend cannot save documents.
    ///
    /// # Errors
    ///
    /// As [`Backend::sketch`]; [`ErrorKind::NotFound`] also for a document closed in Solid
    /// Edge, which is then dropped from the registry. A refusal is the [`Outcome`]'s.
    fn document_save(&self, _spec: &SaveSpec) -> Result<Outcome<Saved>, BackendError> {
        Err(BackendError::Unsupported { what: "saving documents".to_owned() })
    }

    /// `se_close`: close a registered document without saving (`Close(False)`), only when it
    /// has no unsaved changes or `spec.discard`, drop it and its sketches from the registry and
    /// read the document count before and after. The default answers that this backend cannot
    /// close documents.
    ///
    /// # Errors
    ///
    /// As [`Backend::document_save`].
    fn document_close(&self, _spec: &CloseSpec) -> Result<Outcome<Closed>, BackendError> {
        Err(BackendError::Unsupported { what: "closing documents".to_owned() })
    }

    /// `se_export`: write a copy of a registered document to the new file of `spec`
    /// (`SaveCopyAs`, the file checked free again right before), then re-read the document's
    /// `FullName` and `Dirty` and check the file. The default answers that this backend cannot
    /// export documents.
    ///
    /// # Errors
    ///
    /// As [`Backend::document_save`].
    fn document_export(&self, _spec: &ExportSpec) -> Result<Outcome<Exported>, BackendError> {
        Err(BackendError::Unsupported { what: "exporting documents".to_owned() })
    }

    /// `se_set`: resolve `request.target` as [`Backend::generic`] does, read its live type
    /// identity, run `check` on it, and only when that passes read the property (when it can be
    /// read), send the put (not for a dry run) and read the property again. An object read is
    /// not kept. A refusal, before anything is sent or by Solid Edge for the put, is
    /// [`SetOutcome::Refused`]. The default answers that this backend writes no properties.
    ///
    /// # Errors
    ///
    /// As [`Backend::generic`].
    fn generic_set(
        &self,
        _request: &SetRequest,
        _check: SetCheck<'_>,
    ) -> Result<SetOutcome, BackendError> {
        Err(BackendError::Unsupported { what: "writing properties by name".to_owned() })
    }

    /// `se_release`: give back handles the generic calls kept (all, or those named; one that
    /// is not kept refuses the whole request). The default answers that this backend keeps no
    /// handles.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] that concerns the connection.
    fn generic_release(&self, _request: &ReleaseRequest) -> Result<ReleaseOutcome, BackendError> {
        Err(BackendError::Unsupported { what: "releasing kept handles".to_owned() })
    }

    /// `se_data_files`: the configured locations of `request` (`GetGlobalParameter`, only the
    /// constants of [`data_files::LOCATIONS`]) and, when asked, the material libraries with
    /// their materials and densities, read through the material table. Reads only; a refusal of
    /// one read is in the answer, not an error. The default answers that this backend cannot
    /// read them.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] that concerns the whole connection; [`ErrorKind::NotRunning`] when
    /// Solid Edge is not running.
    fn data_files(
        &self,
        _request: &data_files::DataFilesRequest,
    ) -> Result<data_files::DataFilesRead, BackendError> {
        Err(BackendError::Unsupported { what: "reading the data file settings".to_owned() })
    }

    /// Whether Solid Edge asks its questions (`Application.DisplayAlerts`), read without
    /// attaching: `None` when this backend is not attached. The default answers `None`, so a
    /// backend that cannot tell is never asked to change them (`crate::alerts`).
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] of the read.
    fn alerts(&self) -> Result<Option<bool>, BackendError> {
        Ok(None)
    }

    /// Turn Solid Edge's questions on or off (`Application.DisplayAlerts`). Only the alerts
    /// guard calls it (`crate::alerts`); it may attach. The default answers that this backend
    /// cannot change them.
    ///
    /// # Errors
    ///
    /// Any [`BackendError`] of the write.
    fn set_alerts(&self, _on: bool) -> Result<(), BackendError> {
        Err(BackendError::Unsupported { what: "turning alerts on or off".to_owned() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_parse_with_default_and_bounds() {
        assert_eq!(parse_timeout(None), (DEFAULT_TIMEOUT, None));
        assert_eq!(parse_timeout(Some(OsStr::new(" "))), (DEFAULT_TIMEOUT, None));
        assert_eq!(parse_timeout(Some(OsStr::new("2500"))), (Duration::from_millis(2500), None));
        assert_eq!(
            parse_timeout(Some(OsStr::new("5"))),
            (
                MIN_TIMEOUT,
                Some("SE_MCP_TIMEOUT_MS=5 is outside 100 to 600000 ms; using 100 ms".to_owned())
            )
        );
        assert_eq!(parse_timeout(Some(OsStr::new("99999999"))).0, MAX_TIMEOUT);
        assert_eq!(
            parse_timeout(Some(OsStr::new("ten"))),
            (
                DEFAULT_TIMEOUT,
                Some(
                    "SE_MCP_TIMEOUT_MS=\"ten\" is not a number of milliseconds; using 10000 ms"
                        .to_owned()
                )
            )
        );
        let env = crate::paths::FixedEnv(&[(TIMEOUT_ENV, "750")]);
        assert_eq!(timeout_from_env(&env).0, Duration::from_millis(750));
    }

    #[test]
    fn document_kinds_map_to_words() {
        let words: Vec<String> = (0..=14).map(|n| DocumentKind::from_raw(n).label()).collect();
        assert_eq!(
            words,
            [
                "type 0",
                "part",
                "draft",
                "assembly",
                "sheet metal",
                "unspecified type",
                "weldment",
                "weldment assembly",
                "synchronous part",
                "synchronous sheet metal",
                "synchronous assembly",
                "assembly viewer",
                "part viewer",
                "draft viewer",
                "type 14"
            ]
        );
    }

    #[test]
    fn errors_have_kinds_and_sentences() {
        let e = BackendError::Timeout { what: "Documents.Count".to_owned(), waited: MIN_TIMEOUT };
        assert_eq!(e.kind(), ErrorKind::Timeout);
        assert_eq!(
            e.to_string(),
            "Solid Edge did not answer Documents.Count within 100 ms (SE_MCP_TIMEOUT_MS)."
        );
        assert!(e.is_unresponsive());
        assert!(BackendError::Busy { detail: "x".into() }.is_unresponsive());
        let e = BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() };
        assert_eq!(e.kind(), ErrorKind::NotRunning);
        assert!(!e.is_unresponsive());
        assert!(e.to_string().contains("this server never starts it"), "{e}");
    }
}
