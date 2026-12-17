// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writing an index: [`IndexBuilder`] and [`BuildReport`].

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};

use super::error::DbError;
use super::link::{self, LinkOutcome};
use super::schema::{APPLICATION_ID, SCHEMA};
use super::signature::{LogicalKind, logical_members, signature};
use super::text::present;
use super::{
    MAX_META_BYTES, MAX_SAMPLE_ID_BYTES, META_SCHEMA_VERSION, SAMPLE_PROGRAMS_PREFIX,
    SCHEMA_VERSION,
};
use crate::help::{
    HelpPage, Language, PageContent, PageKind, PageName, ProgramFile, SampleFile, SampleLanguage,
    Toc,
};
use crate::idl::{InterfaceKind, Library, RecordKind, TypeDef, TypeFlags};

/// Type flag bits stored in `types.flags`.
pub(crate) const TYPE_DUAL: i64 = 1;
pub(crate) const TYPE_OLEAUTOMATION: i64 = 2;
pub(crate) const TYPE_HIDDEN: i64 = 4;
pub(crate) const TYPE_RESTRICTED: i64 = 8;
pub(crate) const TYPE_NONEXTENSIBLE: i64 = 16;
pub(crate) const TYPE_NONCREATABLE: i64 = 32;

fn type_flags(flags: &TypeFlags) -> i64 {
    let mut out = 0;
    for (set, bit) in [
        (flags.dual, TYPE_DUAL),
        (flags.oleautomation, TYPE_OLEAUTOMATION),
        (flags.hidden, TYPE_HIDDEN),
        (flags.restricted, TYPE_RESTRICTED),
        (flags.nonextensible, TYPE_NONEXTENSIBLE),
        (flags.noncreatable, TYPE_NONCREATABLE),
    ] {
        if set {
            out |= bit;
        }
    }
    out
}

/// The columns of a `types` row that depend on the kind of type.
struct TypeHeader<'a> {
    kind: &'static str,
    uuid: Option<&'a str>,
    base: Option<&'a str>,
    help: Option<&'a str>,
    flags: i64,
    alias: Option<String>,
}

impl<'a> TypeHeader<'a> {
    fn of(ty: &'a TypeDef) -> Self {
        let plain = |kind, help: &'a Option<String>| Self {
            kind,
            uuid: None,
            base: None,
            help: help.as_deref(),
            flags: 0,
            alias: None,
        };
        match ty {
            TypeDef::Interface(i) => Self {
                kind: match i.kind {
                    InterfaceKind::Interface => "interface",
                    InterfaceKind::Dispinterface => "dispinterface",
                },
                uuid: i.uuid.as_deref(),
                base: i.base.as_deref(),
                help: i.help_string.as_deref(),
                flags: type_flags(&i.flags),
                alias: None,
            },
            TypeDef::Coclass(c) => Self {
                uuid: c.uuid.as_deref(),
                flags: type_flags(&c.flags),
                ..plain("coclass", &c.help_string)
            },
            TypeDef::Enum(e) => Self { uuid: e.uuid.as_deref(), ..plain("enum", &e.help_string) },
            TypeDef::Alias(a) => {
                Self { alias: Some(a.target.to_string()), ..plain("alias", &a.help_string) }
            }
            TypeDef::Record(r) => plain(
                match r.kind {
                    RecordKind::Struct => "struct",
                    RecordKind::Union => "union",
                },
                &r.help_string,
            ),
            TypeDef::Module(m) => plain("module", &m.help_string),
        }
    }
}

/// A count that cannot overflow.
fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Whether `path` is a SQLite file carrying the index's application id. Reads the 100-byte
/// SQLite header only; never opens the file as a database.
pub(crate) fn is_index_file(path: &Path) -> Result<bool, DbError> {
    let io = |source| DbError::Io { path: path.to_path_buf(), source };
    let mut header = Vec::with_capacity(100);
    File::open(path).map_err(io)?.take(100).read_to_end(&mut header).map_err(io)?;
    let magic = header.get(..16) == Some(b"SQLite format 3\0".as_slice());
    let app_id =
        header.get(68..72).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(i32::from_be_bytes);
    Ok(magic && app_id == Some(APPLICATION_ID))
}

/// Refuse to replace anything at `path` that is not an index.
fn check_replaceable(path: &Path) -> Result<(), DbError> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(DbError::Io { path: path.to_path_buf(), source }),
        Ok(meta) if !meta.is_file() => Err(DbError::RefuseOverwrite { path: path.to_path_buf() }),
        Ok(_) => {
            if is_index_file(path)? {
                Ok(())
            } else {
                Err(DbError::RefuseOverwrite { path: path.to_path_buf() })
            }
        }
    }
}

/// How many help pages of one kind were linked to signatures and how many were not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageMatch {
    /// Pages linked to a library, type or member from the signatures.
    pub matched: u64,
    /// Pages kept without a link (see [`UnmatchedPage`]).
    pub unmatched: u64,
}

/// Why a help page could not be linked to the signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UnmatchReason {
    /// The page's library label maps to no library that was added.
    NoLibrary,
    /// The library has no type of the page's type name (nor does any other library).
    NoType,
    /// The type was found, but neither it, its twin, nor the event interfaces of its classes
    /// has a member of the page's member name.
    NoMember,
}

impl UnmatchReason {
    /// A short tag, as stored in the database: `no-library`, `no-type`, `no-member`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoLibrary => "no-library",
            Self::NoType => "no-type",
            Self::NoMember => "no-member",
        }
    }
}

/// A help page that documents something the signatures do not have. It stays in the index and
/// can be searched and looked up, flagged as help-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmatchedPage {
    /// The page's file name.
    pub file_name: String,
    /// The kind of page.
    pub kind: PageKind,
    /// Why it was not linked.
    pub reason: UnmatchReason,
}

/// How a help library label was mapped to a library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelRule {
    /// The label is the library name (case-insensitive).
    SameName,
    /// The label names no library; it was mapped to the one library, among those no label names,
    /// that defines the most of the type names the label's pages document.
    TypeOverlap {
        /// How many of the label's type names the library defines.
        shared_types: u64,
    },
    /// No library could be chosen.
    Unmapped,
}

/// The library a help library label (the part of a page name before the first `~`) maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelMapping {
    /// The label as found in page names.
    pub label: String,
    /// The library name, when one was chosen.
    pub library: Option<String>,
    /// How it was chosen.
    pub rule: LabelRule,
}

/// What [`IndexBuilder::finish`] wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildReport {
    /// Rows per table, by table name, in a fixed order.
    pub rows: Vec<(&'static str, u64)>,
    /// Help pages linked and not linked, per page kind (library, type, member list, member).
    pub pages: Vec<(PageKind, PageMatch)>,
    /// Every help page that was not linked, with the reason, in file-name order.
    pub unmatched: Vec<UnmatchedPage>,
    /// How each help library label was mapped.
    pub labels: Vec<LabelMapping>,
    /// Interfaces merged into the group of a dispinterface twin (they answer under its name).
    pub twin_interfaces: u64,
    /// The time from [`IndexBuilder::create`] to the end of [`IndexBuilder::finish`].
    pub duration: Duration,
}

impl BuildReport {
    /// The row count of one table, 0 when the table is not listed.
    #[must_use]
    pub fn rows_in(&self, table: &str) -> u64 {
        self.rows.iter().find(|(t, _)| *t == table).map_or(0, |(_, n)| *n)
    }

    /// The match counts for one page kind.
    #[must_use]
    pub fn pages_of(&self, kind: PageKind) -> PageMatch {
        self.pages.iter().find(|(k, _)| *k == kind).map(|(_, m)| *m).unwrap_or_default()
    }
}

/// The tables whose row counts are reported, with their count queries. The SQL is fixed text.
pub(crate) const COUNTED_TABLES: [(&str, &str); 17] = [
    ("libraries", "SELECT count(*) FROM libraries"),
    ("types", "SELECT count(*) FROM types"),
    ("members", "SELECT count(*) FROM members"),
    ("params", "SELECT count(*) FROM params"),
    ("enum_values", "SELECT count(*) FROM enum_values"),
    ("coclass_interfaces", "SELECT count(*) FROM coclass_interfaces"),
    ("constants", "SELECT count(*) FROM constants"),
    ("docs", "SELECT count(*) FROM docs"),
    ("doc_params", "SELECT count(*) FROM doc_params"),
    ("doc_code", "SELECT count(*) FROM doc_code"),
    ("doc_links", "SELECT count(*) FROM doc_links"),
    ("doc_constants", "SELECT count(*) FROM doc_constants"),
    ("topics", "SELECT count(*) FROM topics"),
    ("topic_links", "SELECT count(*) FROM topic_links"),
    ("toc", "SELECT count(*) FROM toc"),
    ("samples", "SELECT count(*) FROM samples"),
    ("items", "SELECT count(*) FROM items"),
];

/// Builds an index file.
///
/// Everything is written into a temporary file next to the target inside one transaction;
/// [`finish`](Self::finish) links the help pages to the signatures, fills the search index,
/// commits and renames the file over the target in one step. Dropping the builder without
/// `finish`, or any error, removes the temporary file and leaves an existing index untouched.
///
/// Signatures come first ([`add_library`](Self::add_library)); help pages, the table of contents
/// and samples are optional enrichment and can be added in any order before `finish`.
pub struct IndexBuilder {
    conn: Option<Connection>,
    target: PathBuf,
    temp: PathBuf,
    started: Instant,
}

impl std::fmt::Debug for IndexBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexBuilder").field("target", &self.target).finish_non_exhaustive()
    }
}

impl Drop for IndexBuilder {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            drop(conn.close());
            // Best effort: nothing to report from a destructor.
            drop(fs::remove_file(&self.temp));
        }
    }
}

fn language_tag(language: &Language) -> String {
    match language {
        Language::Unspecified => String::new(),
        other => other.fence_tag().to_owned(),
    }
}

impl IndexBuilder {
    /// Start building an index that [`finish`](Self::finish) will write to `path`.
    ///
    /// # Errors
    ///
    /// [`DbError::RefuseOverwrite`] when something other than an index already exists at
    /// `path` (an index of any schema version may be replaced); [`DbError::Io`] or
    /// [`DbError::Sqlite`] when the temporary file cannot be created.
    pub fn create(path: &Path) -> Result<Self, DbError> {
        check_replaceable(path)?;
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let file_name = file_name.unwrap_or_else(|| "index".to_owned());
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let temp =
            path.with_file_name(format!(".{file_name}.{}-{nanos}.building", std::process::id()));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|source| DbError::Io { path: temp.clone(), source })?;
        let mut builder =
            Self { conn: None, target: path.to_path_buf(), temp, started: Instant::now() };
        let conn = Connection::open(&builder.temp).map_err(DbError::sqlite("create the index"));
        // From here on, dropping `builder` removes the temporary file.
        builder.conn = Some(conn?);
        builder.init()?;
        Ok(builder)
    }

    fn conn(&self) -> Result<&Connection, DbError> {
        self.conn.as_ref().ok_or(DbError::NotAnIndex { path: self.temp.clone() })
    }

    fn init(&self) -> Result<(), DbError> {
        let conn = self.conn()?;
        // The file is private until the rename, so durability during the build buys nothing.
        conn.execute_batch(&format!(
            "PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF; PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -65536; PRAGMA application_id = {APPLICATION_ID};
             PRAGMA user_version = {SCHEMA_VERSION};"
        ))
        .map_err(DbError::sqlite("configure the index"))?;
        conn.execute_batch("BEGIN").map_err(DbError::sqlite("begin the build"))?;
        conn.execute_batch(SCHEMA).map_err(DbError::sqlite("create the schema"))?;
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)",
            params![META_SCHEMA_VERSION, SCHEMA_VERSION.to_string()],
        )
        .map_err(DbError::sqlite("write the schema version"))?;
        Ok(())
    }

    /// Record a provenance value under `key`, replacing an earlier one. Well-known keys are the
    /// `META_*` constants of this module; `schema_version` is reserved.
    ///
    /// # Errors
    ///
    /// [`DbError::ReservedMetaKey`] for `schema_version`, [`DbError::InputTooLong`] when the
    /// key or value is over [`MAX_META_BYTES`].
    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<(), DbError> {
        if key.eq_ignore_ascii_case(META_SCHEMA_VERSION) {
            return Err(DbError::ReservedMetaKey { key: key.to_owned() });
        }
        for (what, text) in [("metadata key", key), ("metadata value", value)] {
            if text.len() > MAX_META_BYTES {
                return Err(DbError::InputTooLong {
                    what,
                    length: text.len(),
                    limit: MAX_META_BYTES,
                });
            }
        }
        self.conn()?
            .prepare_cached("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)")
            .and_then(|mut s| s.execute(params![key, value]))
            .map_err(DbError::sqlite("write metadata"))?;
        Ok(())
    }

    /// Add one library's signatures: its types, members (property accessors merged), parameters,
    /// enum values, coclass interfaces, aliases, records and module constants. Interfaces that
    /// are the vtable twin of a dispinterface join its group (see the module docs).
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when a row cannot be written.
    pub fn add_library(&mut self, library: &Library) -> Result<(), DbError> {
        let conn = self.conn()?;
        let err = DbError::sqlite("write a library");
        let mut insert_library = conn
            .prepare_cached(
                "INSERT INTO libraries (name, uuid, version, help_string, imports)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(DbError::sqlite("write a library"))?;
        insert_library
            .execute(params![
                library.name,
                library.uuid,
                library.version,
                present(library.help_string.as_deref()),
                library.imports.join(", "),
            ])
            .map_err(err)?;
        let library_id = conn.last_insert_rowid();

        let groups = link::twin_groups(library);
        let event_groups = link::event_groups(library, &groups);

        let mut type_ids: Vec<i64> = Vec::with_capacity(library.types.len());
        let mut insert_type = conn
            .prepare_cached(
                "INSERT INTO types (library_id, position, name, kind, uuid, base, help_string,
                                    flags, alias_target)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )
            .map_err(DbError::sqlite("write a type"))?;
        for (position, ty) in library.types.iter().enumerate() {
            let header = TypeHeader::of(ty);
            let TypeHeader { kind, uuid, base, help, flags, alias } = header;

            insert_type
                .execute(params![
                    library_id,
                    to_i64(position),
                    ty.name(),
                    kind,
                    uuid,
                    base,
                    present(help),
                    flags,
                    alias,
                ])
                .map_err(DbError::sqlite("write a type"))?;
            type_ids.push(conn.last_insert_rowid());
        }

        let mut set_group = conn
            .prepare_cached("UPDATE types SET group_id = ?1, events = ?2 WHERE id = ?3")
            .map_err(DbError::sqlite("group twin types"))?;
        for (index, id) in type_ids.iter().enumerate() {
            let canonical = groups.get(index).copied().unwrap_or(index);
            let group_id = type_ids.get(canonical).copied().unwrap_or(*id);
            let events = event_groups.contains(&canonical);
            set_group
                .execute(params![group_id, events, id])
                .map_err(DbError::sqlite("group twin types"))?;
        }

        for (index, ty) in library.types.iter().enumerate() {
            let Some(&type_id) = type_ids.get(index) else { continue };
            let canonical = groups.get(index).copied().unwrap_or(index);
            let events = event_groups.contains(&canonical);
            self.insert_type_body(type_id, ty, events)?;
        }
        Ok(())
    }

    fn insert_type_body(&self, type_id: i64, ty: &TypeDef, events: bool) -> Result<(), DbError> {
        let conn = self.conn()?;
        let err = || DbError::sqlite("write a member");
        match ty {
            TypeDef::Interface(interface) => {
                let mut insert_member = conn
                    .prepare_cached(
                        "INSERT INTO members (type_id, position, name, kind, access, accessors,
                                              dispid, return_type, flags, help_string, signature)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    )
                    .map_err(err())?;
                let mut insert_param = conn
                    .prepare_cached(
                        "INSERT INTO params (member_id, position, name, type_text, direction,
                                             optional, default_value)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .map_err(err())?;
                for (position, member) in logical_members(&interface.members).iter().enumerate() {
                    let kind = match member.kind {
                        LogicalKind::Property => "property",
                        LogicalKind::Method if events => "event",
                        LogicalKind::Method => "method",
                    };
                    insert_member
                        .execute(params![
                            type_id,
                            to_i64(position),
                            member.name,
                            kind,
                            member.access.map(|a| a.as_str()),
                            member.accessors.join(" "),
                            member.dispid,
                            member.value_type,
                            member.flags,
                            member.help_string,
                            signature(member, events),
                        ])
                        .map_err(err())?;
                    let member_id = conn.last_insert_rowid();
                    for (index, param) in member.params.iter().enumerate() {
                        let direction = match param.direction {
                            crate::idl::ParamDirection::In => "in",
                            crate::idl::ParamDirection::Out => "out",
                            crate::idl::ParamDirection::InOut => "in-out",
                        };
                        insert_param
                            .execute(params![
                                member_id,
                                to_i64(index),
                                param.name,
                                param.ty.to_string(),
                                direction,
                                param.optional,
                                param.default_value,
                            ])
                            .map_err(err())?;
                    }
                }
            }
            TypeDef::Coclass(coclass) => {
                let mut insert = conn
                    .prepare_cached(
                        "INSERT INTO coclass_interfaces (type_id, position, name,
                             is_dispinterface, is_default, is_source, is_restricted)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    )
                    .map_err(err())?;
                for (position, i) in coclass.interfaces.iter().enumerate() {
                    insert
                        .execute(params![
                            type_id,
                            to_i64(position),
                            i.name,
                            i.is_dispinterface,
                            i.default,
                            i.source,
                            i.restricted,
                        ])
                        .map_err(err())?;
                }
            }
            TypeDef::Enum(e) => {
                let mut insert = conn
                    .prepare_cached(
                        "INSERT INTO enum_values (type_id, position, name, value, help_string)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )
                    .map_err(err())?;
                for (position, v) in e.values.iter().enumerate() {
                    insert
                        .execute(params![
                            type_id,
                            to_i64(position),
                            v.name,
                            v.value,
                            present(v.help_string.as_deref()),
                        ])
                        .map_err(err())?;
                }
            }
            TypeDef::Module(m) => {
                let mut insert = conn
                    .prepare_cached(
                        "INSERT INTO constants (type_id, position, name, type_text, value)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )
                    .map_err(err())?;
                for (position, c) in m.constants.iter().enumerate() {
                    insert
                        .execute(params![
                            type_id,
                            to_i64(position),
                            c.name,
                            c.ty.to_string(),
                            c.value
                        ])
                        .map_err(err())?;
                }
            }
            TypeDef::Alias(_) | TypeDef::Record(_) => {}
        }
        Ok(())
    }

    /// Add one parsed help page. API pages (library, type, member list, member) are stored and
    /// linked to the signatures in [`finish`](Self::finish); topic pages become topics. Blank
    /// texts are stored as absent.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when a row cannot be written.
    pub fn add_help_page(&mut self, page: &HelpPage) -> Result<(), DbError> {
        let conn = self.conn()?;
        let err = || DbError::sqlite("write a help page");
        let api = match &page.content {
            PageContent::Topic(topic) => {
                let stem = match &page.name {
                    PageName::Topic { stem } => stem.clone(),
                    other => other.type_name().unwrap_or(&page.file_name).to_owned(),
                };
                conn.prepare_cached(
                    "INSERT INTO topics (topic_id, file_name, title, body) VALUES (?1, ?2, ?3, ?4)",
                )
                .and_then(|mut s| {
                    s.execute(params![stem, page.file_name, page.title.trim(), topic.text])
                })
                .map_err(err())?;
                let topic_row = conn.last_insert_rowid();
                let mut insert = conn
                    .prepare_cached(
                        "INSERT INTO topic_links (topic_id, position, text, href, target)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )
                    .map_err(err())?;
                for (position, link) in page.see_also.iter().enumerate() {
                    insert
                        .execute(params![
                            topic_row,
                            to_i64(position),
                            link.text,
                            link.href,
                            link.target
                        ])
                        .map_err(err())?;
                }
                return Ok(());
            }
            PageContent::Api(api) => api,
        };
        let page_kind = match page.name.kind() {
            PageKind::Library => "library",
            PageKind::Type => "type",
            PageKind::Members => "members",
            PageKind::Member => "member",
            // An API body under a topic name cannot be linked; keep it as an unmatched page.
            PageKind::Topic => "topic",
        };
        let access = api.access.map(|a| match a {
            crate::help::PropertyAccess::ReadOnly => "read-only",
            crate::help::PropertyAccess::ReadWrite => "read-write",
            crate::help::PropertyAccess::WriteOnly => "write-only",
        });
        conn.prepare_cached(
            "INSERT INTO docs (file_name, page_kind, api_kind, label, type_name, member_name, title,
                               kind_line, access, description, returns, remarks, example_text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        )
        .and_then(|mut s| {
            s.execute(params![
                page.file_name,
                page_kind,
                link::api_kind_name(api.kind),
                page.name.library().unwrap_or(""),
                page.name.type_name(),
                page.name.member(),
                page.title.trim(),
                present(api.kind_line.as_deref()),
                access,
                present(Some(&api.description)),
                present(api.returns.as_deref()),
                present(api.remarks.as_deref()),
                present(api.example_text.as_deref()),
            ])
        })
        .map_err(err())?;
        let doc_id = conn.last_insert_rowid();
        let mut insert_param = conn
            .prepare_cached(
                "INSERT INTO doc_params (doc_id, position, name, description) VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(err())?;
        for (position, p) in api.parameters.iter().enumerate() {
            insert_param
                .execute(params![
                    doc_id,
                    to_i64(position),
                    p.name.trim(),
                    present(Some(&p.description))
                ])
                .map_err(err())?;
        }
        let mut insert_code = conn
            .prepare_cached(
                "INSERT INTO doc_code (doc_id, section, position, language, code)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(err())?;
        for (section, blocks) in [("syntax", &api.syntax), ("example", &api.examples)] {
            for (position, block) in blocks.iter().enumerate() {
                insert_code
                    .execute(params![
                        doc_id,
                        section,
                        to_i64(position),
                        language_tag(&block.language),
                        block.code,
                    ])
                    .map_err(err())?;
            }
        }
        let mut insert_link = conn
            .prepare_cached(
                "INSERT INTO doc_links (doc_id, position, text, href, target) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(err())?;
        for (position, link) in page.see_also.iter().enumerate() {
            insert_link
                .execute(params![doc_id, to_i64(position), link.text, link.href, link.target])
                .map_err(err())?;
        }
        let mut insert_constant = conn
            .prepare_cached(
                "INSERT INTO doc_constants (doc_id, position, name, value, description)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(err())?;
        for (position, c) in api.constants.iter().enumerate() {
            insert_constant
                .execute(params![
                    doc_id,
                    to_i64(position),
                    c.name.trim(),
                    present(Some(&c.value)),
                    present(Some(&c.description)),
                ])
                .map_err(err())?;
        }
        Ok(())
    }

    /// Store the table of contents, replacing an earlier one.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when a row cannot be written.
    pub fn set_toc(&mut self, toc: &Toc) -> Result<(), DbError> {
        let conn = self.conn()?;
        let err = || DbError::sqlite("write the table of contents");
        conn.execute("DELETE FROM toc", []).map_err(err())?;
        let mut insert = conn
            .prepare_cached(
                "INSERT INTO toc (id, title, local, depth, parent) VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .map_err(err())?;
        for (index, entry) in toc.entries.iter().enumerate() {
            insert
                .execute(params![
                    to_i64(index),
                    entry.title,
                    entry.local,
                    to_i64(entry.depth),
                    entry.parent.map(to_i64),
                ])
                .map_err(err())?;
        }
        Ok(())
    }

    /// Add one API sample source file. Its id is `<cs|vb>/<project>/<relative path>`; a later file
    /// with the same id replaces the earlier one. A file whose id would be longer than
    /// [`MAX_SAMPLE_ID_BYTES`] is left out (it could never be opened by id) and `false` returned.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when the row cannot be written.
    pub fn add_sample(&mut self, sample: &SampleFile) -> Result<bool, DbError> {
        let language = sample.language.tag();
        let id = format!("{language}/{}/{}", sample.project, sample.relative_path);
        self.insert_sample(&id, language, &sample.project, &sample.relative_path, &sample.source)
    }

    /// Add one source file of the separately downloaded sample programs. Its id is
    /// `programs/<project>/<relative path>` ([`SAMPLE_PROGRAMS_PREFIX`]), so it never collides
    /// with an API sample of the same project name; a later file with the same id replaces the
    /// earlier one. It is listed, searched and read like any other sample. A file whose id would
    /// be longer than [`MAX_SAMPLE_ID_BYTES`] is left out and `false` returned.
    ///
    /// # Errors
    ///
    /// [`DbError::Sqlite`] when the row cannot be written.
    pub fn add_sample_program(&mut self, program: &ProgramFile) -> Result<bool, DbError> {
        let language = SampleLanguage::from(program.language).tag();
        let id = format!("{SAMPLE_PROGRAMS_PREFIX}{}/{}", program.project, program.relative_path);
        self.insert_sample(&id, language, &program.project, &program.relative_path, &program.source)
    }

    fn insert_sample(
        &mut self,
        id: &str,
        language: &str,
        project: &str,
        path: &str,
        source: &str,
    ) -> Result<bool, DbError> {
        if id.len() > MAX_SAMPLE_ID_BYTES {
            return Ok(false);
        }
        self.conn()?
            .prepare_cached(
                "INSERT OR REPLACE INTO samples (sample_id, language, project, path, source)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .and_then(|mut s| s.execute(params![id, language, project, path, source]))
            .map_err(DbError::sqlite("write a sample"))?;
        Ok(true)
    }

    /// Link the help pages to the signatures, fill the search index, commit, and move the file
    /// over the target.
    ///
    /// # Errors
    ///
    /// [`DbError::RefuseOverwrite`] when, by now, something other than an index sits at the
    /// target; [`DbError::Sqlite`] or [`DbError::Io`] on failure. In every error case the
    /// temporary file is removed and the target is left as it was.
    pub fn finish(mut self) -> Result<BuildReport, DbError> {
        let outcome = link::link_and_index(self.conn()?)?;
        let rows = {
            let conn = self.conn()?;
            // Merge the full-text segments, commit, give the planner statistics, and drop the free
            // pages the merge left behind.
            conn.execute_batch(
                "INSERT INTO search(search) VALUES ('optimize'); COMMIT; ANALYZE; VACUUM;",
            )
            .map_err(DbError::sqlite("commit the index"))?;
            let mut rows = Vec::with_capacity(COUNTED_TABLES.len());
            for (table, sql) in COUNTED_TABLES {
                let n: i64 =
                    conn.query_row(sql, [], |r| r.get(0)).map_err(DbError::sqlite("count rows"))?;
                rows.push((table, u64::try_from(n).unwrap_or(0)));
            }
            rows
        };
        let conn = self.conn.take().ok_or(DbError::NotAnIndex { path: self.temp.clone() })?;
        if let Err((conn, source)) = conn.close() {
            self.conn = Some(conn);
            return Err(DbError::sqlite("close the index")(source));
        }
        // From here on a failure must still remove the temporary file.
        let result = (|| {
            // Flushing needs write access on Windows.
            OpenOptions::new()
                .write(true)
                .open(&self.temp)
                .and_then(|f| f.sync_all())
                .map_err(|source| DbError::Io { path: self.temp.clone(), source })?;
            check_replaceable(&self.target)?;
            fs::rename(&self.temp, &self.target)
                .map_err(|source| DbError::Io { path: self.target.clone(), source })
        })();
        if let Err(err) = result {
            drop(fs::remove_file(&self.temp));
            return Err(err);
        }
        let LinkOutcome { pages, unmatched, labels, twin_interfaces } = outcome;
        Ok(BuildReport {
            rows,
            pages,
            unmatched,
            labels,
            twin_interfaces,
            duration: self.started.elapsed(),
        })
    }

    /// The path the index will be written to.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }
}
