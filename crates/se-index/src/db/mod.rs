// SPDX-License-Identifier: MIT OR Apache-2.0
//! The index database: a local SQLite file with full-text search, built from parsed signatures
//! and optional help data, and the typed queries the lookup tools answer from.
//!
//! The database is built on the user's machine from their own Solid Edge type libraries or SDK
//! and is never committed or redistributed.
//!
//! # Building
//!
//! [`IndexBuilder`] takes already-parsed data: [`Library`](crate::idl::Library) values (from the
//! IDL parser, or from installed type libraries read into the same model), and optionally help
//! pages, the table of contents and sample files. Signatures are the source of truth; a help page
//! only enriches the library, type or member it documents. Everything works with signatures
//! alone: help fields are then empty and [`Index::stats`] says what is missing.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use se_index::db::{Index, IndexBuilder, SearchFilters};
//! use se_index::idl::{ParseOptions, parse_idl};
//!
//! let idl = r#"
//!     [uuid(00000000-0000-0000-0000-000000000001)]
//!     library DemoLib {
//!         [uuid(00000000-0000-0000-0000-000000000002)]
//!         dispinterface Demo {
//!             properties:
//!             methods:
//!                 [id(1), propget, helpstring("The girth")] long Girth();
//!         };
//!     };
//! "#;
//! let dir = std::env::temp_dir().join(format!("se-index-doc-{}", std::process::id()));
//! std::fs::create_dir_all(&dir)?;
//! let path = dir.join("index.sqlite");
//! let mut builder = IndexBuilder::create(&path)?;
//! for library in &parse_idl(idl, &ParseOptions::default())?.libraries {
//!     builder.add_library(library)?;
//! }
//! builder.set_meta("source_kind", "idl")?;
//! let report = builder.finish()?;
//! assert_eq!(report.rows_in("members"), 1);
//!
//! let index = Index::open(&path)?;
//! let hits = index.search("girth", &SearchFilters::default(), 10, 0)?;
//! assert_eq!(hits.hits[0].qualified_name, "Demo.Girth");
//! assert_eq!(index.member("demo", "GIRTH", None)?[0].signature.as_deref(), Some("Girth: long"));
//! # drop(index);
//! # std::fs::remove_dir_all(&dir)?;
//! # Ok(())
//! # }
//! ```
//!
//! # Schema
//!
//! Signature tables (`libraries`, `types`, `members`, `params`, `enum_values`,
//! `coclass_interfaces`, `constants`), help tables (`docs`, `doc_params`, `doc_code`,
//! `doc_links`, `doc_constants`, `topics`, `topic_links`, `toc`, `samples`), `meta` with the
//! schema version and provenance, and the search tables: `items` (one row per searchable thing)
//! and `search`, a contentless FTS5 table over four columns (names, identifier words split at
//! case changes, owning type, prose) whose rowid is the `items` id. Property accessors are merged
//! into one member row with its access; every member stores its canonical signature (see
//! [`IndexBuilder`] and the signature rules below).
//!
//! # Signatures
//!
//! Methods render as `Spin(Heading: SpinDirection, [Speed: VARIANT], [Twists: long = -1]) ->
//! IDispatch*` (no `-> ...` when nothing is returned), properties as `Count: long` or
//! `Item(Index: long): VARIANT`, events as `Wobbled(Amount: double)`. Parameters are prefixed
//! `out ` / `in out ` by direction, bracketed when optional, `= value` for defaults, `...` for the
//! last parameter of a `vararg` member.
//!
//! # Twins and help matching
//!
//! [`IndexBuilder::finish`] links help pages to signatures by these rules; nothing about
//! particular libraries is built in.
//!
//! - **Twins.** A type library usually declares each automation object twice: a dispinterface
//!   and a vtable interface with the same members under another name. A dispinterface written
//!   `dispinterface D { interface I; }` groups with `I`; otherwise an interface joins a
//!   dispinterface of its library that shares enough member names (at least 80% of the
//!   dispinterface's and half of the interface's) or, for a dispinterface declared without
//!   members, whose name is part of the interface's name. The longest such name wins, then the
//!   most shared members; without a name match only a unique best counts. The dispinterface names
//!   the group and either name answers for it.
//! - **Help labels.** Help page names start with a library label. A label equal to a library
//!   name (ignoring case) maps to it; any other label maps to the library, among those no label
//!   names, that defines strictly the most of the type names the label's pages document.
//! - **Pages.** A type page links to the type of its name in the mapped library, or else to the
//!   only library defining that name. A member page links to the member of its name in the type's
//!   twin group, then (for a class page) in the class's interfaces, then in the event interfaces
//!   of the classes implementing the type; an enumeration value or module constant also counts.
//!   The first page for a row wins. A page that links nowhere is kept, flagged with an
//!   [`UnmatchReason`], searchable as help-only, and listed in the [`BuildReport`].
//! - **Members.** Property accessors merge into one member whose [`Access`] follows from the
//!   accessors declared; members of an interface a coclass lists as `[source]` are events. Blank
//!   or whitespace-only help text counts as absent.

mod build;
mod error;
mod link;
mod query;
mod schema;
mod signature;
mod text;

pub use build::{
    BuildReport, IndexBuilder, LabelMapping, LabelRule, PageMatch, UnmatchReason, UnmatchedPage,
};
pub use error::{DbError, SqliteError};
pub use query::{
    Access, ClassInterface, CodeSample, Direction, EnumInfo, EnumValueHit, EnumValueInfo, HitKind,
    Index, IndexStats, MatchKind, MemberDetail, MemberKind, MemberSummary, ParamInfo, Sample,
    SampleSummary, SearchFilters, SearchHit, SearchResults, SeeAlso, TocItem, Topic,
    TypeAttributes, TypeEntry, TypeInfo, TypeKind, WalkSkipped,
};

/// The schema version this build reads and writes. [`Index::open`] refuses any other.
///
/// Version 2 added the sample programs to the `samples` table (ids starting with
/// [`SAMPLE_PROGRAMS_PREFIX`], languages `cpp` and `vb6` besides `cs` and `vb`).
pub const SCHEMA_VERSION: i64 = 2;

/// The first segment of the id of every sample-program file
/// ([`IndexBuilder::add_sample_program`]); API sample ids start with their language tag instead.
pub const SAMPLE_PROGRAMS_PREFIX: &str = "programs/";

/// The `meta` key holding [`SCHEMA_VERSION`]; written by the builder, reserved.
pub const META_SCHEMA_VERSION: &str = "schema_version";
/// Provenance key: where the signatures came from, e.g. `type libraries` or `idl`.
pub const META_SOURCE_KIND: &str = "source_kind";
/// Provenance key: the Solid Edge version the type libraries came from, when known.
pub const META_SOLID_EDGE_VERSION: &str = "solid_edge_version";
/// Provenance key: the SDK version the IDL and help came from, when known.
pub const META_SDK_VERSION: &str = "sdk_version";
/// Provenance key: the version of the tool that built the index.
pub const META_TOOL_VERSION: &str = "tool_version";
/// Provenance key: when the index was built, as supplied by the caller.
pub const META_BUILT_AT: &str = "built_at";

/// The longest metadata key or value accepted, in bytes.
pub const MAX_META_BYTES: usize = 4096;
/// The longest name (type, member, enum, library, topic, sample id) a lookup accepts, in bytes.
pub const MAX_NAME_BYTES: usize = 256;
/// The longest sample id, in bytes: the builder leaves out a sample whose id would be longer, and
/// [`Index::sample`] (and the MCP tools) accept ids up to this length, so every listed id can be
/// opened.
pub const MAX_SAMPLE_ID_BYTES: usize = MAX_NAME_BYTES;
/// The longest search query used, in bytes; longer queries are cut.
pub const MAX_QUERY_BYTES: usize = 1024;
/// The most hits one search returns.
pub const MAX_SEARCH_LIMIT: usize = 100;
/// The largest search offset.
pub const MAX_OFFSET: usize = 10_000;
/// The most rows a listing lookup returns.
pub const MAX_LIST_LIMIT: usize = 500;
