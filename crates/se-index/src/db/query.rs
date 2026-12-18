// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading an index: [`Index`] and the typed answers of its queries.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};

use super::build::{
    COUNTED_TABLES, TYPE_DUAL, TYPE_HIDDEN, TYPE_NONCREATABLE, TYPE_NONEXTENSIBLE,
    TYPE_OLEAUTOMATION, TYPE_RESTRICTED, is_index_file,
};
use super::error::DbError;
use super::link::{ITEM_ENUM, ITEM_ENUM_VALUE, ITEM_MEMBER, ITEM_SAMPLE, ITEM_TOPIC, ITEM_TYPE};
use super::signature::{FLAG_HIDDEN, FLAG_RESTRICTED, FLAG_VARARG};
use super::text::{first_present, fts_query, key, one_line, present, query_terms, truncate_to};
use super::{
    MAX_LIST_LIMIT, MAX_NAME_BYTES, MAX_OFFSET, MAX_QUERY_BYTES, MAX_SAMPLE_ID_BYTES,
    MAX_SEARCH_LIMIT, META_SCHEMA_VERSION, SCHEMA_VERSION,
};
use crate::help::SampleLanguage;

mod browse;
mod walk;

pub use browse::TypeEntry;
pub use walk::WalkSkipped;

/// What a search hit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitKind {
    /// An interface, dispinterface, coclass, alias, record or module.
    Type,
    /// A method, property, event or module constant.
    Member,
    /// An enumeration.
    Enum,
    /// One value of an enumeration.
    EnumValue,
    /// A programmer's-guide topic.
    Topic,
    /// A sample source file.
    Sample,
}

impl HitKind {
    /// Every kind.
    pub const ALL: [Self; 6] =
        [Self::Type, Self::Member, Self::Enum, Self::EnumValue, Self::Topic, Self::Sample];

    fn code(self) -> i64 {
        match self {
            Self::Type => ITEM_TYPE,
            Self::Member => ITEM_MEMBER,
            Self::Enum => ITEM_ENUM,
            Self::EnumValue => ITEM_ENUM_VALUE,
            Self::Topic => ITEM_TOPIC,
            Self::Sample => ITEM_SAMPLE,
        }
    }

    fn from_code(code: i64) -> Self {
        Self::ALL.into_iter().find(|k| k.code() == code).unwrap_or(Self::Type)
    }
}

/// How a hit matched the query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MatchKind {
    /// The query is the hit's identifier (ignoring case, spaces and underscores), or
    /// `Type.Member` / `Library.Type` for a two-word query.
    Exact,
    /// The one-word query starts the hit's identifier.
    Prefix,
    /// The words occur in the hit's names, split identifier words, owner or prose.
    Text,
}

/// Narrows a [`Index::search`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilters {
    /// Only hits from this library (case-insensitive). Topics and samples have no library.
    pub library: Option<String>,
    /// Only hits of these kinds; empty means every kind.
    pub kinds: Vec<HitKind>,
}

/// One search hit.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// What it is.
    pub kind: HitKind,
    /// The library, for API hits.
    pub library: Option<String>,
    /// The name: identifier, topic title or sample file name.
    pub name: String,
    /// `Type.Member`, `Enum.Value`, the type name, the topic id or the sample id.
    pub qualified_name: String,
    /// The canonical signature of members and enum values.
    pub signature: Option<String>,
    /// One line of description, when there is one.
    pub summary: Option<String>,
    /// How it matched; hits are ordered by this first.
    pub match_kind: MatchKind,
    /// The full-text relevance (higher is better), for ordering within a match kind.
    pub score: f64,
    /// The hit comes from a help page whose subject is not in the signatures.
    pub help_only: bool,
}

/// One page of search hits.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResults {
    /// The hits, best first.
    pub hits: Vec<SearchHit>,
    /// How many hits there are in all, for paging.
    pub total: u64,
    /// The offset used (after clamping).
    pub offset: usize,
    /// The limit used (after clamping).
    pub limit: usize,
    /// `false` when no item held every query word and the hits hold any of them instead.
    pub all_terms: bool,
}

/// The kind of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TypeKind {
    /// A vtable interface.
    Interface,
    /// A dispinterface.
    Dispinterface,
    /// A creatable class (coclass).
    Coclass,
    /// An enumeration.
    Enum,
    /// A typedef naming another type.
    Alias,
    /// A structure.
    Struct,
    /// A union.
    Union,
    /// A module of constants.
    Module,
    /// Known only from a help page; the signatures do not have it.
    HelpOnly,
}

impl TypeKind {
    fn parse(text: &str) -> Self {
        match text {
            "interface" => Self::Interface,
            "dispinterface" => Self::Dispinterface,
            "coclass" => Self::Coclass,
            "enum" => Self::Enum,
            "alias" => Self::Alias,
            "struct" => Self::Struct,
            "union" => Self::Union,
            "module" => Self::Module,
            _ => Self::HelpOnly,
        }
    }
}

/// Attribute flags of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeAttributes {
    /// `dual`.
    pub dual: bool,
    /// `oleautomation`.
    pub oleautomation: bool,
    /// `hidden`.
    pub hidden: bool,
    /// `restricted`.
    pub restricted: bool,
    /// `nonextensible`.
    pub nonextensible: bool,
    /// `noncreatable`.
    pub noncreatable: bool,
}

impl TypeAttributes {
    fn from_bits(bits: i64) -> Self {
        Self {
            dual: bits & TYPE_DUAL != 0,
            oleautomation: bits & TYPE_OLEAUTOMATION != 0,
            hidden: bits & TYPE_HIDDEN != 0,
            restricted: bits & TYPE_RESTRICTED != 0,
            nonextensible: bits & TYPE_NONEXTENSIBLE != 0,
            noncreatable: bits & TYPE_NONCREATABLE != 0,
        }
    }
}

/// What a member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberKind {
    /// A method.
    Method,
    /// A property (its accessors merged; see [`Access`]).
    Property,
    /// An event: a method of an interface a class fires (`[source]`).
    Event,
    /// A module constant or an enumeration value.
    Constant,
}

impl MemberKind {
    fn parse(text: &str) -> Self {
        match text {
            "property" => Self::Property,
            "event" => Self::Event,
            "constant" => Self::Constant,
            _ => Self::Method,
        }
    }
}

/// The access of a property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Only a getter.
    ReadOnly,
    /// A getter and a setter.
    ReadWrite,
    /// Only a setter.
    WriteOnly,
}

impl Access {
    fn parse(text: Option<&str>) -> Option<Self> {
        match text? {
            "read-only" => Some(Self::ReadOnly),
            "read-write" => Some(Self::ReadWrite),
            "write-only" => Some(Self::WriteOnly),
            _ => None,
        }
    }
}

/// A member as listed on its type.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberSummary {
    /// The member name.
    pub name: String,
    /// What it is.
    pub kind: MemberKind,
    /// For properties, the access.
    pub access: Option<Access>,
    /// The canonical signature; `None` for help-only members.
    pub signature: Option<String>,
    /// One line of description, when there is one.
    pub description: Option<String>,
    /// The dispatch id.
    pub dispid: Option<i32>,
    /// `hidden`.
    pub hidden: bool,
    /// `restricted`.
    pub restricted: bool,
    /// The type that declares it (the type itself, its twin, or an event interface).
    pub declared_in: String,
}

/// One interface a coclass lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassInterface {
    /// The interface name.
    pub name: String,
    /// `[default]`.
    pub default: bool,
    /// `[source]`: an event interface.
    pub source: bool,
    /// `[restricted]`.
    pub restricted: bool,
}

/// One value of an enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValueInfo {
    /// The constant name.
    pub name: String,
    /// The value; `None` only for help-only enumerations whose page gives no number.
    pub value: Option<i64>,
    /// Its description, when there is one.
    pub description: Option<String>,
}

/// A type with its members grouped: the answer of [`Index::type_by_name`].
#[derive(Debug, Clone, PartialEq)]
pub struct TypeInfo {
    /// The library (for a help-only type, the library its help label maps to, else the label).
    pub library: String,
    /// The name of the type (for twins, the dispinterface's name).
    pub name: String,
    /// What it is.
    pub kind: TypeKind,
    /// Other names that answer for the same object (its vtable twin).
    pub other_names: Vec<String>,
    /// The `uuid`.
    pub uuid: Option<String>,
    /// The base interface.
    pub base: Option<String>,
    /// For an alias, the aliased type.
    pub alias_target: Option<String>,
    /// The description: the help page's, else the help string.
    pub description: Option<String>,
    /// The remarks of the help page.
    pub remarks: Option<String>,
    /// Attribute flags.
    pub attributes: TypeAttributes,
    /// Properties.
    pub properties: Vec<MemberSummary>,
    /// Methods.
    pub methods: Vec<MemberSummary>,
    /// Events: the members of the type when it is an event interface, plus those of the event
    /// interfaces of the classes that implement it.
    pub events: Vec<MemberSummary>,
    /// Module constants.
    pub constants: Vec<MemberSummary>,
    /// Enumeration values.
    pub enum_values: Vec<EnumValueInfo>,
    /// For a coclass, the interfaces it lists.
    pub interfaces: Vec<ClassInterface>,
    /// The coclasses that list this type (or its twin) as a non-event interface.
    pub implemented_by: Vec<String>,
    /// A help page documents the type.
    pub has_help: bool,
}

/// The direction of a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// `[in]`.
    In,
    /// `[out]`.
    Out,
    /// `[in, out]`.
    InOut,
}

/// One parameter of a member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamInfo {
    /// The name.
    pub name: String,
    /// The declared type; `None` for help-only members.
    pub type_text: Option<String>,
    /// The direction; `None` for help-only members.
    pub direction: Option<Direction>,
    /// `[optional]` or with a default value.
    pub optional: bool,
    /// The default value as written.
    pub default_value: Option<String>,
    /// The description from the help page, matched by parameter name.
    pub description: Option<String>,
}

/// A code block from a help page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeSample {
    /// The language tag (`vb`, `vbnet`, `csharp`, `cpp`, other labels in lower case); empty when
    /// the page gave none.
    pub language: String,
    /// The code.
    pub code: String,
}

/// A see-also link of a help page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeeAlso {
    /// The link text.
    pub text: String,
    /// The page it points to, for local links.
    pub target: Option<String>,
}

/// Everything about one member: the answer of [`Index::member`].
#[derive(Debug, Clone, PartialEq)]
pub struct MemberDetail {
    /// The library.
    pub library: String,
    /// The type it was looked up through (for twins, the dispinterface's name).
    pub type_name: String,
    /// The type that declares it.
    pub declared_in: String,
    /// The member name.
    pub name: String,
    /// What it is.
    pub kind: MemberKind,
    /// For properties, the access.
    pub access: Option<Access>,
    /// The accessors declared: `method`, `get`, `put`, `putref`, `field`; `const` for constants.
    pub accessors: Vec<String>,
    /// The dispatch id.
    pub dispid: Option<i32>,
    /// The canonical signature; `None` for help-only members.
    pub signature: Option<String>,
    /// The return or property type; `None` when nothing is returned or for help-only members.
    pub return_type: Option<String>,
    /// The parameters, in order.
    pub params: Vec<ParamInfo>,
    /// Parameters the help page describes under names the signature does not use.
    pub other_help_params: Vec<ParamInfo>,
    /// `hidden`.
    pub hidden: bool,
    /// `restricted`.
    pub restricted: bool,
    /// `vararg`.
    pub vararg: bool,
    /// The description: the help page's, else the help string.
    pub description: Option<String>,
    /// The help page's kind line, e.g. its property-type line.
    pub kind_line: Option<String>,
    /// The help page's return text.
    pub returns: Option<String>,
    /// The help page's remarks.
    pub remarks: Option<String>,
    /// The help page's syntax blocks.
    pub syntax: Vec<CodeSample>,
    /// The help page's examples.
    pub examples: Vec<CodeSample>,
    /// Example prose outside the code.
    pub example_text: Option<String>,
    /// See-also links.
    pub see_also: Vec<SeeAlso>,
    /// The help page's file name, when one documents the member.
    pub help_page: Option<String>,
    /// Known only from a help page; the signatures do not have it.
    pub help_only: bool,
}

/// An enumeration: the answer of [`Index::enum_by_name`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumInfo {
    /// The library.
    pub library: String,
    /// The enumeration name.
    pub name: String,
    /// The description: the help page's, else the help string.
    pub description: Option<String>,
    /// The values in declaration order.
    pub values: Vec<EnumValueInfo>,
    /// Known only from a help page.
    pub help_only: bool,
}

/// One enumeration value found by [`Index::enum_value_lookup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValueHit {
    /// The library.
    pub library: String,
    /// The enumeration.
    pub enum_name: String,
    /// The constant name.
    pub name: String,
    /// The value.
    pub value: i64,
    /// Its description, when there is one.
    pub description: Option<String>,
}

/// A programmer's-guide topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    /// The topic id: the page file name without its extension.
    pub id: String,
    /// The title.
    pub title: String,
    /// The page file name.
    pub file_name: String,
    /// The body as plain text with fenced code.
    pub text: String,
    /// The titles of the enclosing table-of-contents entries, outermost first.
    pub path: Vec<String>,
    /// See-also links.
    pub see_also: Vec<SeeAlso>,
}

/// One table-of-contents entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocItem {
    /// The entry's position in the table of contents.
    pub index: u64,
    /// The title.
    pub title: String,
    /// The page it opens, if any.
    pub page: Option<String>,
    /// The topic id, when the page is a topic in the index.
    pub topic_id: Option<String>,
    /// The entry has children.
    pub has_children: bool,
}

/// A sample source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// `<cs|vb>/<project>/<relative path>` for an API sample, `programs/<project>/<relative
    /// path>` for a sample program.
    pub id: String,
    /// The language.
    pub language: SampleLanguage,
    /// The project folder.
    pub project: String,
    /// The path inside the project.
    pub path: String,
    /// The source text.
    pub source: String,
}

/// A sample in a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleSummary {
    /// `<cs|vb>/<project>/<relative path>` for an API sample, `programs/<project>/<relative
    /// path>` for a sample program.
    pub id: String,
    /// The language.
    pub language: SampleLanguage,
    /// The project folder.
    pub project: String,
    /// The path inside the project.
    pub path: String,
    /// The number of lines: a last line counts whether or not a line break ends it, and an empty
    /// file has none.
    pub lines: u64,
}

/// What an index holds: the answer of [`Index::stats`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStats {
    /// The schema version.
    pub schema_version: i64,
    /// Provenance from the metadata table (source kind, versions, build time), by key.
    pub meta: Vec<(String, String)>,
    /// Rows per table.
    pub rows: Vec<(&'static str, u64)>,
    /// Help pages linked to signatures.
    pub matched_help_pages: u64,
    /// Help pages kept without a link.
    pub unmatched_help_pages: u64,
    /// Whether any help enrichment is present (API pages, topics or samples).
    pub has_help: bool,
    /// What the index lacks, in words, e.g. `help pages`, `table of contents`, `samples`.
    pub missing: Vec<&'static str>,
}

/// A read-only connection to an index file.
#[derive(Debug)]
pub struct Index {
    conn: Connection,
    path: PathBuf,
}

fn check_len(what: &'static str, text: &str, limit: usize) -> Result<(), DbError> {
    if text.len() > limit {
        return Err(DbError::InputTooLong { what, length: text.len(), limit });
    }
    Ok(())
}

fn clamp_limit(limit: usize, max: usize) -> usize {
    limit.clamp(1, max)
}

fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn to_u64(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// Parse a number as written in IDL or by a user: decimal, `0x` / `&H` hexadecimal, optional
/// leading `-`. Hex values from `0x80000000` to `0xFFFFFFFF` read as negative 32-bit numbers, as
/// enum constants are stored.
pub(crate) fn parse_number(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let hex = body
        .strip_prefix("0x")
        .or_else(|| body.strip_prefix("0X"))
        .or_else(|| body.strip_prefix("&H"))
        .or_else(|| body.strip_prefix("&h"));
    let value = match hex {
        Some(digits) => {
            let raw = u64::from_str_radix(digits, 16).ok()?;
            match u32::try_from(raw) {
                Ok(small) if raw >= 0x8000_0000 => {
                    i64::from(i32::from_ne_bytes(small.to_ne_bytes()))
                }
                _ => i64::try_from(raw).ok()?,
            }
        }
        None => {
            if body.is_empty() || !body.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            body.parse::<i64>().ok()?
        }
    };
    if negative { value.checked_neg() } else { Some(value) }
}

/// The signature of a module constant.
pub(crate) fn constant_signature(name: &str, ty: &str, value: &str) -> String {
    format!("const {name}: {ty} = {value}")
}

fn doc_code(conn: &Connection, doc_id: i64, section: &str) -> Result<Vec<CodeSample>, DbError> {
    let err = DbError::sqlite;
    conn.prepare_cached(
        "SELECT language, code FROM doc_code WHERE doc_id = ?1 AND section = ?2 ORDER BY position",
    )
    .map_err(err("read code blocks"))?
    .query_map(params![doc_id, section], |r| {
        Ok(CodeSample { language: r.get(0)?, code: r.get(1)? })
    })
    .map_err(err("read code blocks"))?
    .collect::<Result<Vec<_>, _>>()
    .map_err(err("read code blocks"))
}

fn links(conn: &Connection, sql: &str, id: i64) -> Result<Vec<SeeAlso>, DbError> {
    let err = DbError::sqlite;
    conn.prepare_cached(sql)
        .map_err(err("read links"))?
        .query_map([id], |r| Ok(SeeAlso { text: r.get(0)?, target: r.get(1)? }))
        .map_err(err("read links"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err("read links"))
}

/// A doc row's prose.
#[derive(Default)]
struct DocProse {
    file_name: Option<String>,
    kind_line: Option<String>,
    description: Option<String>,
    returns: Option<String>,
    remarks: Option<String>,
    example_text: Option<String>,
}

fn doc_prose(conn: &Connection, doc_id: Option<i64>) -> Result<DocProse, DbError> {
    let Some(id) = doc_id else { return Ok(DocProse::default()) };
    conn.prepare_cached(
        "SELECT file_name, kind_line, description, returns, remarks, example_text FROM docs
         WHERE id = ?1",
    )
    .and_then(|mut s| {
        s.query_row([id], |r| {
            Ok(DocProse {
                file_name: r.get(0)?,
                kind_line: r.get(1)?,
                description: r.get(2)?,
                returns: r.get(3)?,
                remarks: r.get(4)?,
                example_text: r.get(5)?,
            })
        })
        .optional()
    })
    .map_err(DbError::sqlite("read a help page"))
    .map(Option::unwrap_or_default)
}

fn doc_params(conn: &Connection, doc_id: i64) -> Result<Vec<(String, Option<String>)>, DbError> {
    let err = DbError::sqlite;
    conn.prepare_cached(
        "SELECT name, description FROM doc_params WHERE doc_id = ?1 ORDER BY position",
    )
    .map_err(err("read help parameters"))?
    .query_map([doc_id], |r| Ok((r.get(0)?, r.get(1)?)))
    .map_err(err("read help parameters"))?
    .collect::<Result<Vec<_>, _>>()
    .map_err(err("read help parameters"))
}

/// A signature type row.
struct TypeRow {
    id: i64,
    library_id: i64,
    library: String,
    name: String,
    kind: String,
    uuid: Option<String>,
    base: Option<String>,
    help: Option<String>,
    flags: i64,
    alias_target: Option<String>,
    group_id: i64,
    doc_id: Option<i64>,
}

const TYPE_COLUMNS: &str = "t.id, t.library_id, l.name, t.name, t.kind, t.uuid, t.base,
    t.help_string, t.flags, t.alias_target, coalesce(t.group_id, t.id), t.doc_id";

fn type_row(r: &Row<'_>) -> rusqlite::Result<TypeRow> {
    Ok(TypeRow {
        id: r.get(0)?,
        library_id: r.get(1)?,
        library: r.get(2)?,
        name: r.get(3)?,
        kind: r.get(4)?,
        uuid: r.get(5)?,
        base: r.get(6)?,
        help: r.get(7)?,
        flags: r.get(8)?,
        alias_target: r.get(9)?,
        group_id: r.get(10)?,
        doc_id: r.get(11)?,
    })
}

impl Index {
    /// Open an index read-only.
    ///
    /// # Errors
    ///
    /// [`DbError::Missing`] when there is no file at `path`, [`DbError::NotAnIndex`] when the
    /// file is not an index built by this crate, [`DbError::SchemaMismatch`] when it was built
    /// with another schema version (rebuild it), [`DbError::Sqlite`] or [`DbError::Io`] when it
    /// cannot be read.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        match fs::metadata(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(DbError::Missing { path: path.to_path_buf() });
            }
            Err(source) => return Err(DbError::Io { path: path.to_path_buf(), source }),
            Ok(meta) if !meta.is_file() => {
                return Err(DbError::NotAnIndex { path: path.to_path_buf() });
            }
            Ok(_) => {}
        }
        if !is_index_file(path)? {
            return Err(DbError::NotAnIndex { path: path.to_path_buf() });
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(DbError::sqlite("open the index"))?;
        let found: Option<i64> = conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [META_SCHEMA_VERSION], |r| {
                r.get::<_, String>(0)
            })
            .ok()
            .and_then(|v| v.trim().parse().ok());
        if found != Some(SCHEMA_VERSION) {
            return Err(DbError::SchemaMismatch {
                path: path.to_path_buf(),
                found,
                expected: SCHEMA_VERSION,
            });
        }
        conn.execute_batch("PRAGMA query_only = 1").map_err(DbError::sqlite("open the index"))?;
        Ok(Self { conn, path: path.to_path_buf() })
    }

    /// The file this index was opened from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Full-text search over names and prose.
    ///
    /// The query is split into words (runs of letters and digits; everything else, including
    /// quotes and FTS operators, only separates), at most 16, after cutting it to
    /// [`MAX_QUERY_BYTES`]. Each word matches as a prefix; an item must hold every word, and if
    /// none does, items holding any word are returned with [`SearchResults::all_terms`] `false`.
    /// Hits are ordered: exact identifier matches, then identifier prefix matches (types and
    /// enumerations before members, then values, topics, samples), then by BM25 relevance with
    /// names weighted 10, split identifier words 6, the owning type 2 and prose 1. `limit` is
    /// clamped to 1..=[`MAX_SEARCH_LIMIT`] and `offset` to [`MAX_OFFSET`]. A query without words
    /// returns no hits.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when the database cannot be read.
    pub fn search(
        &self,
        query: &str,
        filters: &SearchFilters,
        limit: usize,
        offset: usize,
    ) -> Result<SearchResults, DbError> {
        let limit = clamp_limit(limit, MAX_SEARCH_LIMIT);
        let offset = offset.min(MAX_OFFSET);
        let terms = query_terms(truncate_to(query, MAX_QUERY_BYTES));
        let empty = SearchResults { hits: Vec::new(), total: 0, offset, limit, all_terms: true };
        if terms.is_empty() {
            return Ok(empty);
        }
        let library = filters.library.as_deref().map(|l| truncate_to(l, MAX_NAME_BYTES));
        let mask: i64 = if filters.kinds.is_empty() {
            HitKind::ALL.iter().fold(0, |m, k| m | (1 << k.code()))
        } else {
            filters.kinds.iter().fold(0, |m, k| m | (1 << k.code()))
        };
        let exact = terms.concat();
        let qualified = match terms.as_slice() {
            [a, b] => format!("{a}.{b}"),
            _ => String::new(),
        };
        let prefix = match terms.as_slice() {
            [only] => only.clone(),
            _ => String::new(),
        };
        let mut all_terms = true;
        let mut fts = fts_query(&terms, "AND");
        let count = |fts: &str| -> Result<u64, DbError> {
            self.conn
                .prepare_cached(
                    "SELECT count(*) FROM search JOIN items i ON i.id = search.rowid
                     WHERE search MATCH ?1 AND (?2 IS NULL OR i.library = ?2 COLLATE NOCASE)
                       AND ((?3 >> i.kind) & 1) = 1",
                )
                .and_then(|mut s| s.query_row(params![fts, library, mask], |r| r.get::<_, i64>(0)))
                .map(to_u64)
                .map_err(DbError::sqlite("count search hits"))
        };
        let mut total = count(&fts)?;
        if total == 0 && terms.len() > 1 {
            fts = fts_query(&terms, "OR");
            total = count(&fts)?;
            all_terms = false;
        }
        if total == 0 {
            return Ok(SearchResults { all_terms, ..empty });
        }
        let err = DbError::sqlite;
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT i.kind, i.library, i.name, i.qualified, i.signature, i.summary, i.help_only,
                        bm25(search, 10.0, 6.0, 2.0, 1.0) AS rank,
                        CASE WHEN instr(i.name_keys, ' ' || ?4 || ' ') > 0 OR i.qual_key = ?5
                                  THEN 0
                             WHEN ?6 <> '' AND instr(i.name_keys, ' ' || ?6) > 0 THEN 1
                             ELSE 2 END AS tier
                 FROM search JOIN items i ON i.id = search.rowid
                 WHERE search MATCH ?1 AND (?2 IS NULL OR i.library = ?2 COLLATE NOCASE)
                   AND ((?3 >> i.kind) & 1) = 1
                 ORDER BY tier,
                          CASE WHEN tier < 2 THEN (CASE i.kind WHEN 0 THEN 0 WHEN 2 THEN 0
                               WHEN 1 THEN 1 WHEN 3 THEN 2 WHEN 4 THEN 3 ELSE 4 END) ELSE 0 END,
                          rank, i.help_only, i.qualified
                 LIMIT ?7 OFFSET ?8",
            )
            .map_err(err("search"))?;
        let hits = stmt
            .query_map(
                params![
                    fts,
                    library,
                    mask,
                    exact,
                    qualified,
                    prefix,
                    to_i64(limit),
                    to_i64(offset)
                ],
                |r| {
                    let tier: i64 = r.get(8)?;
                    let rank: f64 = r.get(7)?;
                    Ok(SearchHit {
                        kind: HitKind::from_code(r.get(0)?),
                        library: r.get(1)?,
                        name: r.get(2)?,
                        qualified_name: r.get(3)?,
                        signature: r.get(4)?,
                        summary: r.get(5)?,
                        help_only: r.get(6)?,
                        match_kind: match tier {
                            0 => MatchKind::Exact,
                            1 => MatchKind::Prefix,
                            _ => MatchKind::Text,
                        },
                        score: -rank,
                    })
                },
            )
            .map_err(err("search"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("search"))?;
        Ok(SearchResults { hits, total, offset, limit, all_terms })
    }

    fn types_named(&self, name: &str, library: Option<&str>) -> Result<Vec<TypeRow>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(&format!(
                "SELECT {TYPE_COLUMNS} FROM types t JOIN libraries l ON l.id = t.library_id
                 WHERE t.name = ?1 AND (?2 IS NULL OR l.name = ?2)
                 ORDER BY l.id, t.position"
            ))
            .map_err(err("look up a type"))?
            .query_map(params![name, library], type_row)
            .map_err(err("look up a type"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("look up a type"))
    }

    fn type_by_id(&self, id: i64) -> Result<Option<TypeRow>, DbError> {
        self.conn
            .prepare_cached(&format!(
                "SELECT {TYPE_COLUMNS} FROM types t JOIN libraries l ON l.id = t.library_id
                 WHERE t.id = ?1"
            ))
            .and_then(|mut s| s.query_row([id], type_row).optional())
            .map_err(DbError::sqlite("look up a type"))
    }

    /// The rows a name lookup answers with: each matching type replaced by the head of its twin
    /// group, duplicates removed.
    fn resolve_types(&self, name: &str, library: Option<&str>) -> Result<Vec<TypeRow>, DbError> {
        let mut out: Vec<TypeRow> = Vec::new();
        for row in self.types_named(name, library)? {
            let head = if row.group_id == row.id {
                row
            } else {
                match self.type_by_id(row.group_id)? {
                    Some(head) => head,
                    None => row,
                }
            };
            if !out.iter().any(|t| t.id == head.id) {
                out.push(head);
            }
        }
        Ok(out)
    }

    /// The interfaces a coclass lists, resolved to their groups: `(group id, source)`.
    fn class_groups(&self, coclass: &TypeRow) -> Result<Vec<(i64, bool)>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT coalesce(t.group_id, t.id), ci.is_source FROM coclass_interfaces ci
                 JOIN types t ON t.library_id = ?2 AND t.name = ci.name
                 WHERE ci.type_id = ?1 ORDER BY ci.position",
            )
            .map_err(err("read class interfaces"))?
            .query_map(params![coclass.id, coclass.library_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err("read class interfaces"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read class interfaces"))
    }

    /// The coclasses listing group `group` as a non-source interface: `(id, name)`.
    fn classes_implementing(&self, group: i64) -> Result<Vec<(i64, String)>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT DISTINCT c.id, c.name FROM types t
                 JOIN coclass_interfaces ci ON ci.name = t.name AND ci.is_source = 0
                 JOIN types c ON c.id = ci.type_id AND c.library_id = t.library_id
                 WHERE coalesce(t.group_id, t.id) = ?1 ORDER BY c.position",
            )
            .map_err(err("read implementing classes"))?
            .query_map([group], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err("read implementing classes"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read implementing classes"))
    }

    /// The groups whose members a type answers with, in order: `(group id, as events)`.
    fn member_groups(&self, t: &TypeRow) -> Result<Vec<(i64, bool)>, DbError> {
        let mut out: Vec<(i64, bool)> = vec![(t.group_id, false)];
        let push = |g: i64, events: bool, out: &mut Vec<(i64, bool)>| {
            if !out.iter().any(|(x, _)| *x == g) {
                out.push((g, events));
            }
        };
        if t.kind == "coclass" {
            let listed = self.class_groups(t)?;
            for &(g, source) in listed.iter().filter(|(_, s)| !s) {
                push(g, source, &mut out);
            }
            for &(g, source) in listed.iter().filter(|(_, s)| *s) {
                push(g, source, &mut out);
            }
        }
        for (coclass, _) in self.classes_implementing(t.group_id)? {
            if let Some(class) = self.type_by_id(coclass)? {
                for (g, source) in self.class_groups(&class)? {
                    if source {
                        push(g, true, &mut out);
                    }
                }
            }
        }
        Ok(out)
    }

    fn group_members(&self, group: i64) -> Result<Vec<MemberSummary>, DbError> {
        let err = DbError::sqlite;
        let rows = self
            .conn
            .prepare_cached(
                "SELECT m.name, m.kind, m.access, m.signature, d.description, m.help_string,
                        m.dispid, m.flags, t.name
                 FROM members m JOIN types t ON t.id = m.type_id
                 LEFT JOIN docs d ON d.id = m.doc_id
                 WHERE coalesce(t.group_id, t.id) = ?1
                 ORDER BY t.id <> coalesce(t.group_id, t.id), t.position, m.position",
            )
            .map_err(err("read members"))?
            .query_map([group], |r| {
                let description: Option<String> = r.get(4)?;
                let help: Option<String> = r.get(5)?;
                let flags: i64 = r.get(7)?;
                let kind: String = r.get(1)?;
                let access: Option<String> = r.get(2)?;
                Ok(MemberSummary {
                    name: r.get(0)?,
                    kind: MemberKind::parse(&kind),
                    access: Access::parse(access.as_deref()),
                    signature: r.get(3)?,
                    description: first_present(&[description.as_deref(), help.as_deref()])
                        .map(one_line),
                    dispid: r.get(6)?,
                    hidden: flags & FLAG_HIDDEN != 0,
                    restricted: flags & FLAG_RESTRICTED != 0,
                    declared_in: r.get(8)?,
                })
            })
            .map_err(err("read members"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read members"))?;
        let mut seen = HashSet::new();
        Ok(rows
            .into_iter()
            .filter(|m| seen.insert((m.name.to_lowercase(), m.kind == MemberKind::Property)))
            .collect())
    }

    fn enum_values(&self, type_id: i64) -> Result<Vec<EnumValueInfo>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT name, value, description FROM enum_values WHERE type_id = ?1
                 ORDER BY position",
            )
            .map_err(err("read enum values"))?
            .query_map([type_id], |r| {
                Ok(EnumValueInfo { name: r.get(0)?, value: r.get(1)?, description: r.get(2)? })
            })
            .map_err(err("read enum values"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read enum values"))
    }

    fn module_constants(&self, t: &TypeRow) -> Result<Vec<MemberSummary>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT name, type_text, value FROM constants WHERE type_id = ?1 ORDER BY position",
            )
            .map_err(err("read constants"))?
            .query_map([t.id], |r| {
                let name: String = r.get(0)?;
                let ty: String = r.get(1)?;
                let value: String = r.get(2)?;
                Ok(MemberSummary {
                    signature: Some(constant_signature(&name, &ty, &value)),
                    name,
                    kind: MemberKind::Constant,
                    access: None,
                    description: None,
                    dispid: None,
                    hidden: false,
                    restricted: false,
                    declared_in: t.name.clone(),
                })
            })
            .map_err(err("read constants"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read constants"))
    }

    fn type_info(&self, t: &TypeRow) -> Result<TypeInfo, DbError> {
        let err = DbError::sqlite;
        let group_rows: Vec<(String, Option<String>, Option<i64>)> = self
            .conn
            .prepare_cached(
                "SELECT name, help_string, doc_id FROM types
                 WHERE coalesce(group_id, id) = ?1 AND id <> ?1 ORDER BY position",
            )
            .map_err(err("read twins"))?
            .query_map([t.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err("read twins"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read twins"))?;
        let doc_id = t.doc_id.or_else(|| group_rows.iter().find_map(|(_, _, d)| *d));
        let doc = doc_prose(&self.conn, doc_id)?;
        let mut description_sources = vec![doc.description.as_deref(), t.help.as_deref()];
        description_sources.extend(group_rows.iter().map(|(_, h, _)| h.as_deref()));
        let description = first_present(&description_sources).map(str::to_owned);

        let (mut properties, mut methods, mut events) = (Vec::new(), Vec::new(), Vec::new());
        let mut seen: HashSet<(String, MemberKind)> = HashSet::new();
        for (group, as_events) in self.member_groups(t)? {
            for m in self.group_members(group)? {
                let kind = if as_events && m.kind == MemberKind::Method {
                    MemberKind::Event
                } else {
                    m.kind
                };
                if !seen.insert((m.name.to_lowercase(), kind)) {
                    continue;
                }
                let m = MemberSummary { kind, ..m };
                match kind {
                    MemberKind::Property => properties.push(m),
                    MemberKind::Event => events.push(m),
                    MemberKind::Method | MemberKind::Constant => methods.push(m),
                }
            }
        }
        let interfaces = if t.kind == "coclass" {
            self.conn
                .prepare_cached(
                    "SELECT name, is_default, is_source, is_restricted FROM coclass_interfaces
                     WHERE type_id = ?1 ORDER BY position",
                )
                .map_err(err("read class interfaces"))?
                .query_map([t.id], |r| {
                    Ok(ClassInterface {
                        name: r.get(0)?,
                        default: r.get(1)?,
                        source: r.get(2)?,
                        restricted: r.get(3)?,
                    })
                })
                .map_err(err("read class interfaces"))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err("read class interfaces"))?
        } else {
            Vec::new()
        };
        let implemented_by = if t.kind == "coclass" {
            Vec::new()
        } else {
            self.classes_implementing(t.group_id)?.into_iter().map(|(_, n)| n).collect()
        };
        let enum_values = if t.kind == "enum" { self.enum_values(t.id)? } else { Vec::new() };
        let constants = if t.kind == "module" { self.module_constants(t)? } else { Vec::new() };
        Ok(TypeInfo {
            library: t.library.clone(),
            name: t.name.clone(),
            kind: TypeKind::parse(&t.kind),
            other_names: group_rows.into_iter().map(|(n, _, _)| n).collect(),
            uuid: t.uuid.clone(),
            base: t.base.clone(),
            alias_target: t.alias_target.clone(),
            description,
            remarks: doc.remarks,
            attributes: TypeAttributes::from_bits(t.flags),
            properties,
            methods,
            events,
            constants,
            enum_values,
            interfaces,
            implemented_by,
            has_help: doc_id.is_some(),
        })
    }

    /// Help-only docs for a type name: `(doc id, page kind, api kind, library or label, type
    /// name, member name)` of unmatched type and member pages.
    fn help_only_docs(
        &self,
        type_name: &str,
        member: Option<&str>,
        library: Option<&str>,
    ) -> Result<Vec<HelpOnlyDoc>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT d.id, d.page_kind, d.api_kind, coalesce(l.name, d.label), d.type_name,
                        d.member_name, d.access
                 FROM docs d LEFT JOIN libraries l ON l.help_label = d.label
                 WHERE d.matched = 0 AND d.page_kind IN ('type', 'member') AND d.type_name = ?1
                   AND (?2 IS NULL OR d.member_name = ?2)
                   AND (?3 IS NULL OR d.label = ?3 OR l.name = ?3)
                 ORDER BY d.file_name, d.id",
            )
            .map_err(err("look up help pages"))?
            .query_map(params![type_name, member, library], |r| {
                Ok(HelpOnlyDoc {
                    id: r.get(0)?,
                    page_kind: r.get(1)?,
                    api_kind: r.get(2)?,
                    library: r.get(3)?,
                    type_name: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    member: r.get(5)?,
                    access: r.get(6)?,
                })
            })
            .map_err(err("look up help pages"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("look up help pages"))
    }

    /// A type and its members, grouped. Lookup is case-insensitive; a vtable twin's name answers
    /// with its dispinterface's group. When the name exists in several libraries (and `library`
    /// does not narrow it), every candidate is returned so the caller can choose; an empty list
    /// means no such type. A type known only from help pages comes back with kind
    /// [`TypeKind::HelpOnly`] and the members its pages document.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when `name` or `library` is over [`MAX_NAME_BYTES`];
    /// [`DbError::Sqlite`] when the database cannot be read.
    pub fn type_by_name(
        &self,
        name: &str,
        library: Option<&str>,
    ) -> Result<Vec<TypeInfo>, DbError> {
        check_len("type name", name, MAX_NAME_BYTES)?;
        check_len("library name", library.unwrap_or(""), MAX_NAME_BYTES)?;
        let name = name.trim();
        let mut out = Vec::new();
        for t in self.resolve_types(name, library)? {
            out.push(self.type_info(&t)?);
        }
        if !out.is_empty() {
            return Ok(out);
        }
        // Help-only: group the unmatched pages by library.
        let docs = self.help_only_docs(name, None, library)?;
        let mut libraries: Vec<String> = Vec::new();
        for d in &docs {
            if !libraries.iter().any(|l| l.eq_ignore_ascii_case(&d.library)) {
                libraries.push(d.library.clone());
            }
        }
        for lib in libraries {
            let mine: Vec<&HelpOnlyDoc> =
                docs.iter().filter(|d| d.library.eq_ignore_ascii_case(&lib)).collect();
            let type_doc = mine.iter().find(|d| d.page_kind == "type");
            let doc = doc_prose(&self.conn, type_doc.map(|d| d.id))?;
            let (mut properties, mut methods, mut events) = (Vec::new(), Vec::new(), Vec::new());
            for d in mine.iter().filter(|d| d.page_kind == "member") {
                let prose = doc_prose(&self.conn, Some(d.id))?;
                let kind = match d.api_kind.as_str() {
                    "property" => MemberKind::Property,
                    "event" => MemberKind::Event,
                    _ => MemberKind::Method,
                };
                let summary = MemberSummary {
                    name: d.member.clone().unwrap_or_default(),
                    kind,
                    access: Access::parse(d.access.as_deref()),
                    signature: None,
                    description: present(prose.description.as_deref()).map(one_line),
                    dispid: None,
                    hidden: false,
                    restricted: false,
                    declared_in: d.type_name.clone(),
                };
                match kind {
                    MemberKind::Property => properties.push(summary),
                    MemberKind::Event => events.push(summary),
                    _ => methods.push(summary),
                }
            }
            let type_name = mine.first().map_or_else(|| name.to_owned(), |d| d.type_name.clone());
            out.push(TypeInfo {
                library: lib,
                name: type_name,
                kind: TypeKind::HelpOnly,
                other_names: Vec::new(),
                uuid: None,
                base: None,
                alias_target: None,
                description: doc.description,
                remarks: doc.remarks,
                attributes: TypeAttributes::default(),
                properties,
                methods,
                events,
                constants: Vec::new(),
                enum_values: Vec::new(),
                interfaces: Vec::new(),
                implemented_by: Vec::new(),
                has_help: true,
            });
        }
        Ok(out)
    }

    /// Everything about one member of a type: signature, dispatch id, parameters with types,
    /// direction, optionality, defaults and (from help) descriptions, return type, access,
    /// description, remarks, examples and see-also links. The member is looked for in the type's
    /// twin group, then (for a coclass) its interfaces, then the event interfaces of the classes
    /// implementing it; module constants and enumeration values answer too. Help-only members
    /// come back with `help_only` set. One entry per matching type; empty when not found.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when a name is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn member(
        &self,
        type_name: &str,
        member: &str,
        library: Option<&str>,
    ) -> Result<Vec<MemberDetail>, DbError> {
        check_len("type name", type_name, MAX_NAME_BYTES)?;
        check_len("member name", member, MAX_NAME_BYTES)?;
        check_len("library name", library.unwrap_or(""), MAX_NAME_BYTES)?;
        let (type_name, member) = (type_name.trim(), member.trim());
        let mut out = Vec::new();
        for t in self.resolve_types(type_name, library)? {
            if let Some(detail) = self.member_of(&t, member)? {
                out.push(detail);
            }
        }
        if out.is_empty() {
            for d in self.help_only_docs(type_name, Some(member), library)? {
                if d.page_kind == "member" {
                    out.push(self.help_only_member(&d)?);
                }
            }
        }
        Ok(out)
    }

    fn member_of(&self, t: &TypeRow, member: &str) -> Result<Option<MemberDetail>, DbError> {
        let err = DbError::sqlite;
        for (group, as_events) in self.member_groups(t)? {
            let row = self
                .conn
                .prepare_cached(
                    "SELECT m.id, m.name, m.kind, m.access, m.accessors, m.dispid, m.return_type,
                            m.flags, m.help_string, m.signature, m.doc_id, t.name
                     FROM members m JOIN types t ON t.id = m.type_id
                     WHERE coalesce(t.group_id, t.id) = ?1 AND m.name = ?2
                     ORDER BY t.id <> coalesce(t.group_id, t.id), t.position,
                              m.kind = 'property' DESC, m.position
                     LIMIT 1",
                )
                .and_then(|mut s| {
                    s.query_row(params![group, member], |r| {
                        Ok(MemberRow {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            kind: r.get(2)?,
                            access: r.get(3)?,
                            accessors: r.get(4)?,
                            dispid: r.get(5)?,
                            return_type: r.get(6)?,
                            flags: r.get(7)?,
                            help: r.get(8)?,
                            signature: r.get(9)?,
                            doc_id: r.get(10)?,
                            declared_in: r.get(11)?,
                        })
                    })
                    .optional()
                })
                .map_err(err("look up a member"))?;
            if let Some(row) = row {
                return self.member_detail(t, row, as_events).map(Some);
            }
        }
        // Module constants and enumeration values.
        if t.kind == "module" {
            let row: Option<(String, String, String)> = self
                .conn
                .prepare_cached(
                    "SELECT name, type_text, value FROM constants WHERE type_id = ?1 AND name = ?2",
                )
                .and_then(|mut s| {
                    s.query_row(params![t.id, member], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                        .optional()
                })
                .map_err(err("look up a constant"))?;
            if let Some((name, ty, value)) = row {
                return Ok(Some(self.constant_detail(t, name, Some(ty), &value, None)));
            }
        }
        if t.kind == "enum" {
            let row: Option<(String, i64, Option<String>)> = self
                .conn
                .prepare_cached(
                    "SELECT name, value, description FROM enum_values WHERE type_id = ?1 AND name = ?2",
                )
                .and_then(|mut s| {
                    s.query_row(params![t.id, member], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                        .optional()
                })
                .map_err(err("look up an enum value"))?;
            if let Some((name, value, description)) = row {
                return Ok(Some(self.constant_detail(
                    t,
                    name,
                    None,
                    &value.to_string(),
                    description,
                )));
            }
        }
        Ok(None)
    }

    fn constant_detail(
        &self,
        t: &TypeRow,
        name: String,
        ty: Option<String>,
        value: &str,
        description: Option<String>,
    ) -> MemberDetail {
        let signature = match &ty {
            Some(ty) => constant_signature(&name, ty, value),
            None => format!("{name} = {value}"),
        };
        MemberDetail {
            library: t.library.clone(),
            type_name: t.name.clone(),
            declared_in: t.name.clone(),
            name,
            kind: MemberKind::Constant,
            access: Some(Access::ReadOnly),
            accessors: vec!["const".to_owned()],
            dispid: None,
            signature: Some(signature),
            return_type: ty,
            params: Vec::new(),
            other_help_params: Vec::new(),
            hidden: false,
            restricted: false,
            vararg: false,
            description,
            kind_line: None,
            returns: None,
            remarks: None,
            syntax: Vec::new(),
            examples: Vec::new(),
            example_text: None,
            see_also: Vec::new(),
            help_page: None,
            help_only: false,
        }
    }

    fn member_detail(
        &self,
        t: &TypeRow,
        row: MemberRow,
        as_events: bool,
    ) -> Result<MemberDetail, DbError> {
        let err = DbError::sqlite;
        let doc = doc_prose(&self.conn, row.doc_id)?;
        let help_params = match row.doc_id {
            Some(id) => doc_params(&self.conn, id)?,
            None => Vec::new(),
        };
        let mut used = vec![false; help_params.len()];
        let params = self
            .conn
            .prepare_cached(
                "SELECT name, type_text, direction, optional, default_value FROM params
                 WHERE member_id = ?1 ORDER BY position",
            )
            .map_err(err("read parameters"))?
            .query_map([row.id], |r| {
                let direction: String = r.get(2)?;
                Ok(ParamInfo {
                    name: r.get(0)?,
                    type_text: r.get(1)?,
                    direction: Some(match direction.as_str() {
                        "out" => Direction::Out,
                        "in-out" => Direction::InOut,
                        _ => Direction::In,
                    }),
                    optional: r.get(3)?,
                    default_value: r.get(4)?,
                    description: None,
                })
            })
            .map_err(err("read parameters"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read parameters"))?
            .into_iter()
            .map(|mut p| {
                if let Some(i) = help_params.iter().position(|(n, _)| key(n) == key(&p.name)) {
                    if let Some(slot) = used.get_mut(i) {
                        *slot = true;
                    }
                    p.description = help_params.get(i).and_then(|(_, d)| d.clone());
                }
                p
            })
            .collect();
        let other_help_params = help_params
            .iter()
            .zip(&used)
            .filter(|(_, used)| !**used)
            .map(|((name, description), _)| help_param(name, description))
            .collect();
        let (syntax, examples, see_also) = match row.doc_id {
            Some(id) => (
                doc_code(&self.conn, id, "syntax")?,
                doc_code(&self.conn, id, "example")?,
                links(
                    &self.conn,
                    "SELECT text, target FROM doc_links WHERE doc_id = ?1 ORDER BY position",
                    id,
                )?,
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        let kind = match MemberKind::parse(&row.kind) {
            MemberKind::Method if as_events => MemberKind::Event,
            other => other,
        };
        let signature = if kind == MemberKind::Event && row.kind == "method" {
            // Rendered as an event: no return part.
            row.signature.split(" -> ").next().unwrap_or(&row.signature).to_owned()
        } else {
            row.signature
        };
        Ok(MemberDetail {
            library: t.library.clone(),
            type_name: t.name.clone(),
            declared_in: row.declared_in,
            name: row.name,
            kind,
            access: Access::parse(row.access.as_deref()),
            accessors: row.accessors.split_whitespace().map(str::to_owned).collect(),
            dispid: row.dispid,
            signature: Some(signature),
            return_type: row.return_type,
            params,
            other_help_params,
            hidden: row.flags & FLAG_HIDDEN != 0,
            restricted: row.flags & FLAG_RESTRICTED != 0,
            vararg: row.flags & FLAG_VARARG != 0,
            description: first_present(&[doc.description.as_deref(), row.help.as_deref()])
                .map(str::to_owned),
            kind_line: doc.kind_line,
            returns: doc.returns,
            remarks: doc.remarks,
            syntax,
            examples,
            example_text: doc.example_text,
            see_also,
            help_page: doc.file_name,
            help_only: false,
        })
    }

    fn help_only_member(&self, d: &HelpOnlyDoc) -> Result<MemberDetail, DbError> {
        let doc = doc_prose(&self.conn, Some(d.id))?;
        let params =
            doc_params(&self.conn, d.id)?.iter().map(|(n, desc)| help_param(n, desc)).collect();
        Ok(MemberDetail {
            library: d.library.clone(),
            type_name: d.type_name.clone(),
            declared_in: d.type_name.clone(),
            name: d.member.clone().unwrap_or_default(),
            kind: match d.api_kind.as_str() {
                "property" => MemberKind::Property,
                "event" => MemberKind::Event,
                _ => MemberKind::Method,
            },
            access: Access::parse(d.access.as_deref()),
            accessors: Vec::new(),
            dispid: None,
            signature: None,
            return_type: None,
            params,
            other_help_params: Vec::new(),
            hidden: false,
            restricted: false,
            vararg: false,
            description: doc.description,
            kind_line: doc.kind_line,
            returns: doc.returns,
            remarks: doc.remarks,
            syntax: doc_code(&self.conn, d.id, "syntax")?,
            examples: doc_code(&self.conn, d.id, "example")?,
            example_text: doc.example_text,
            see_also: links(
                &self.conn,
                "SELECT text, target FROM doc_links WHERE doc_id = ?1 ORDER BY position",
                d.id,
            )?,
            help_page: doc.file_name,
            help_only: true,
        })
    }

    /// An enumeration with its values, numbers and descriptions (case-insensitive name; one
    /// entry per library defining it). Help-only enumerations come from their help page.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when a name is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn enum_by_name(
        &self,
        name: &str,
        library: Option<&str>,
    ) -> Result<Vec<EnumInfo>, DbError> {
        check_len("enum name", name, MAX_NAME_BYTES)?;
        check_len("library name", library.unwrap_or(""), MAX_NAME_BYTES)?;
        let name = name.trim();
        let mut out = Vec::new();
        for t in self.types_named(name, library)?.into_iter().filter(|t| t.kind == "enum") {
            let doc = doc_prose(&self.conn, t.doc_id)?;
            out.push(EnumInfo {
                library: t.library.clone(),
                name: t.name.clone(),
                description: first_present(&[doc.description.as_deref(), t.help.as_deref()])
                    .map(str::to_owned),
                values: self.enum_values(t.id)?,
                help_only: false,
            });
        }
        if out.is_empty() {
            let err = DbError::sqlite;
            for d in self.help_only_docs(name, None, library)? {
                if d.page_kind != "type" || d.api_kind != "enumeration" {
                    continue;
                }
                let doc = doc_prose(&self.conn, Some(d.id))?;
                let values = self
                    .conn
                    .prepare_cached(
                        "SELECT name, value, description FROM doc_constants WHERE doc_id = ?1
                         ORDER BY position",
                    )
                    .map_err(err("read enum constants"))?
                    .query_map([d.id], |r| {
                        let value: Option<String> = r.get(1)?;
                        Ok(EnumValueInfo {
                            name: r.get(0)?,
                            value: value.as_deref().and_then(parse_number),
                            description: r.get(2)?,
                        })
                    })
                    .map_err(err("read enum constants"))?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err("read enum constants"))?;
                out.push(EnumInfo {
                    library: d.library.clone(),
                    name: d.type_name.clone(),
                    description: doc.description,
                    values,
                    help_only: true,
                });
            }
        }
        Ok(out)
    }

    /// Enumeration values by constant name (case-insensitive) or by number (decimal, `0x` or
    /// `&H` hexadecimal, optionally negative), at most `limit` (clamped to
    /// 1..=[`MAX_LIST_LIMIT`]), ordered by enumeration name.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when the input is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn enum_value_lookup(
        &self,
        name_or_number: &str,
        limit: usize,
    ) -> Result<Vec<EnumValueHit>, DbError> {
        check_len("enum value", name_or_number, MAX_NAME_BYTES)?;
        let limit = to_i64(clamp_limit(limit, MAX_LIST_LIMIT));
        let input = name_or_number.trim();
        let map = |r: &Row<'_>| {
            Ok(EnumValueHit {
                library: r.get(0)?,
                enum_name: r.get(1)?,
                name: r.get(2)?,
                value: r.get(3)?,
                description: r.get(4)?,
            })
        };
        let err = DbError::sqlite;
        let base = "SELECT l.name, t.name, v.name, v.value, v.description FROM enum_values v
                    JOIN types t ON t.id = v.type_id JOIN libraries l ON l.id = t.library_id";
        let rows = match parse_number(input) {
            Some(number) => self
                .conn
                .prepare_cached(&format!(
                    "{base} WHERE v.value = ?1 ORDER BY t.name, v.position LIMIT ?2"
                ))
                .map_err(err("look up enum values"))?
                .query_map(params![number, limit], map)
                .map_err(err("look up enum values"))?
                .collect::<Result<Vec<_>, _>>(),
            None => self
                .conn
                .prepare_cached(&format!(
                    "{base} WHERE v.name = ?1 ORDER BY t.name, v.position LIMIT ?2"
                ))
                .map_err(err("look up enum values"))?
                .query_map(params![input, limit], map)
                .map_err(err("look up enum values"))?
                .collect::<Result<Vec<_>, _>>(),
        };
        rows.map_err(err("look up enum values"))
    }

    /// A topic by id (its page name without extension) or by title, case-insensitive.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when the input is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn topic(&self, id_or_title: &str) -> Result<Option<Topic>, DbError> {
        check_len("topic", id_or_title, MAX_NAME_BYTES)?;
        let input = id_or_title.trim();
        let row: Option<(i64, String, String, String, String)> = self
            .conn
            .prepare_cached(
                "SELECT id, topic_id, title, file_name, body FROM topics
                 WHERE topic_id = ?1 OR title = ?1 OR file_name = ?1
                    OR file_name = (SELECT local FROM toc WHERE title = ?1 ORDER BY id LIMIT 1)
                 ORDER BY topic_id = ?1 DESC, title = ?1 DESC, id LIMIT 1",
            )
            .and_then(|mut s| {
                s.query_row([input], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()
            })
            .map_err(DbError::sqlite("look up a topic"))?;
        let Some((id, topic_id, title, file_name, text)) = row else { return Ok(None) };
        let see_also = links(
            &self.conn,
            "SELECT text, target FROM topic_links WHERE topic_id = ?1 ORDER BY position",
            id,
        )?;
        Ok(Some(Topic {
            id: topic_id,
            title,
            path: self.toc_path(&file_name)?,
            file_name,
            text,
            see_also,
        }))
    }

    /// The titles of the table-of-contents entries enclosing the entry that opens `file_name`.
    fn toc_path(&self, file_name: &str) -> Result<Vec<String>, DbError> {
        let err = DbError::sqlite;
        let mut parent: Option<i64> = self
            .conn
            .prepare_cached("SELECT parent FROM toc WHERE local = ?1 ORDER BY id LIMIT 1")
            .and_then(|mut s| s.query_row([file_name], |r| r.get(0)).optional())
            .map_err(err("read the table of contents"))?
            .flatten();
        let mut path = Vec::new();
        // The parent of an entry always comes before it, so the walk ends; the bound is a guard.
        for _ in 0..256 {
            let Some(id) = parent else { break };
            let row: Option<(String, Option<i64>)> = self
                .conn
                .prepare_cached("SELECT title, parent FROM toc WHERE id = ?1 AND (parent IS NULL OR parent < id)")
                .and_then(|mut s| s.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).optional())
                .map_err(err("read the table of contents"))?;
            let Some((title, next)) = row else { break };
            path.push(title);
            parent = next;
        }
        path.reverse();
        Ok(path)
    }

    /// The table-of-contents entries below `parent` (a topic id, page name or entry title,
    /// case-insensitive), or the top-level entries for `None`. `Ok(None)` when `parent` names no
    /// entry.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when `parent` is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn list_topics(&self, parent: Option<&str>) -> Result<Option<Vec<TocItem>>, DbError> {
        let err = DbError::sqlite;
        let parent_id: Option<i64> = match parent {
            None => None,
            Some(p) => {
                check_len("topic", p, MAX_NAME_BYTES)?;
                let p = p.trim();
                let id: Option<i64> = self
                    .conn
                    .prepare_cached(
                        "SELECT id FROM toc WHERE local = ?1 OR title = ?1
                            OR local = (SELECT file_name FROM topics WHERE topic_id = ?1 LIMIT 1)
                         ORDER BY title = ?1 DESC, id LIMIT 1",
                    )
                    .and_then(|mut s| s.query_row([p], |r| r.get(0)).optional())
                    .map_err(err("read the table of contents"))?;
                match id {
                    Some(id) => Some(id),
                    None => return Ok(None),
                }
            }
        };
        let items = self
            .conn
            .prepare_cached(
                "SELECT e.id, e.title, e.local,
                        (SELECT topic_id FROM topics WHERE file_name = e.local LIMIT 1),
                        EXISTS (SELECT 1 FROM toc c WHERE c.parent = e.id)
                 FROM toc e WHERE e.parent IS ?1 ORDER BY e.id",
            )
            .map_err(err("read the table of contents"))?
            .query_map([parent_id], |r| {
                Ok(TocItem {
                    index: to_u64(r.get(0)?),
                    title: r.get(1)?,
                    page: r.get(2)?,
                    topic_id: r.get(3)?,
                    has_children: r.get(4)?,
                })
            })
            .map_err(err("read the table of contents"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("read the table of contents"))?;
        Ok(Some(items))
    }

    /// One sample source file by id (`<cs|vb>/<project>/<path>` or `programs/<project>/<path>`,
    /// case-insensitive).
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when `id` is over [`MAX_SAMPLE_ID_BYTES`]; [`DbError::Sqlite`] when
    /// the database cannot be read.
    pub fn sample(&self, id: &str) -> Result<Option<Sample>, DbError> {
        check_len("sample id", id, MAX_SAMPLE_ID_BYTES)?;
        self.conn
            .prepare_cached(
                "SELECT sample_id, language, project, path, source FROM samples WHERE sample_id = ?1",
            )
            .and_then(|mut s| {
                s.query_row([id.trim()], |r| {
                    let language: String = r.get(1)?;
                    Ok(Sample {
                        id: r.get(0)?,
                        language: sample_language(&language),
                        project: r.get(2)?,
                        path: r.get(3)?,
                        source: r.get(4)?,
                    })
                })
                .optional()
            })
            .map_err(DbError::sqlite("read a sample"))
    }

    /// The sample files, optionally of one project (case-insensitive), ordered by id.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when `project` is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn list_samples(&self, project: Option<&str>) -> Result<Vec<SampleSummary>, DbError> {
        check_len("project", project.unwrap_or(""), MAX_NAME_BYTES)?;
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(
                "SELECT sample_id, language, project, path,
                        CASE WHEN length(source) = 0 THEN 0
                             ELSE length(source) - length(replace(source, char(10), ''))
                                  + (substr(source, -1) <> char(10))
                        END
                 FROM samples WHERE ?1 IS NULL OR project = ?1 ORDER BY sample_id",
            )
            .map_err(err("list samples"))?
            .query_map([project.map(str::trim)], |r| {
                let language: String = r.get(1)?;
                Ok(SampleSummary {
                    id: r.get(0)?,
                    language: sample_language(&language),
                    project: r.get(2)?,
                    path: r.get(3)?,
                    lines: to_u64(r.get(4)?),
                })
            })
            .map_err(err("list samples"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("list samples"))
    }

    /// Row counts, provenance and what the index lacks.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when the database cannot be read.
    pub fn stats(&self) -> Result<IndexStats, DbError> {
        let err = DbError::sqlite;
        let meta = self
            .conn
            .prepare_cached("SELECT key, value FROM meta ORDER BY key")
            .map_err(err("read metadata"))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err("read metadata"))?
            .collect::<Result<Vec<(String, String)>, _>>()
            .map_err(err("read metadata"))?;
        let mut rows = Vec::with_capacity(COUNTED_TABLES.len());
        for (table, sql) in COUNTED_TABLES {
            let n: i64 = self.conn.query_row(sql, [], |r| r.get(0)).map_err(err("count rows"))?;
            rows.push((table, to_u64(n)));
        }
        let (matched, unmatched): (i64, i64) = self
            .conn
            .query_row(
                "SELECT coalesce(sum(matched), 0), coalesce(sum(1 - matched), 0) FROM docs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(err("count help pages"))?;
        let count = |table: &str| rows.iter().find(|(t, _)| *t == table).map_or(0, |(_, n)| *n);
        let mut missing = Vec::new();
        if count("docs") == 0 {
            missing.push("help pages");
        }
        if count("topics") == 0 {
            missing.push("guide topics");
        }
        if count("toc") == 0 {
            missing.push("table of contents");
        }
        if count("samples") == 0 {
            missing.push("samples");
        }
        let has_help = count("docs") > 0 || count("topics") > 0 || count("samples") > 0;
        Ok(IndexStats {
            schema_version: SCHEMA_VERSION,
            meta,
            rows,
            matched_help_pages: to_u64(matched),
            unmatched_help_pages: to_u64(unmatched),
            has_help,
            missing,
        })
    }
}

fn help_param(name: &str, description: &Option<String>) -> ParamInfo {
    ParamInfo {
        name: name.to_owned(),
        type_text: None,
        direction: None,
        optional: false,
        default_value: None,
        description: description.clone(),
    }
}

fn sample_language(tag: &str) -> SampleLanguage {
    SampleLanguage::from_tag(tag).unwrap_or(SampleLanguage::CSharp)
}

struct HelpOnlyDoc {
    id: i64,
    page_kind: String,
    api_kind: String,
    library: String,
    type_name: String,
    member: Option<String>,
    access: Option<String>,
}

struct MemberRow {
    id: i64,
    name: String,
    kind: String,
    access: Option<String>,
    accessors: String,
    dispid: Option<i32>,
    return_type: Option<String>,
    flags: i64,
    help: Option<String>,
    signature: String,
    doc_id: Option<i64>,
    declared_in: String,
}

#[cfg(test)]
mod tests {
    use super::parse_number;

    #[test]
    fn parses_numbers() {
        assert_eq!(parse_number("16"), Some(16));
        assert_eq!(parse_number(" -2 "), Some(-2));
        assert_eq!(parse_number("0x10"), Some(16));
        assert_eq!(parse_number("&HFFFFFFFE"), Some(-2));
        assert_eq!(parse_number("0x100000000"), Some(4_294_967_296));
        assert_eq!(parse_number("spinLeft"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("-"), None);
        assert_eq!(parse_number("1e3"), None);
    }
}
