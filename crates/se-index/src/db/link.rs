// SPDX-License-Identifier: MIT OR Apache-2.0
//! Twin grouping, help-page linking and the search index, run by the builder.
//!
//! **Twins.** A type library usually declares each automation object twice: as a dispinterface
//! and as a vtable interface with the same members under another name. The names follow no
//! single pattern, so twins are found by structure: a dispinterface written as
//! `dispinterface D { interface I; }` groups with `I`; otherwise an interface joins a
//! dispinterface of the same library that shares enough member names with it (at least 80% of
//! the dispinterface's and half of the interface's) or, for a dispinterface declared without
//! members, whose name is part of the interface's name. The dispinterface whose name is the
//! longest part of the interface's name wins, then the one sharing the most members; without a
//! name match, only a unique best counts. The dispinterface names the group; lookups by either
//! name answer with it.
//!
//! **Help labels.** Help page names start with a library label. A label equal to a library name
//! (case-insensitive) maps to it. Any other label maps to the library, among those no label
//! names, that defines the most of the type names the label's pages document, if one library has
//! strictly the most. Nothing about particular libraries is built in.
//!
//! **Pages.** A type page links to the type of its name in the mapped library (or, failing that,
//! to the only library defining the name); a member page to the member of that name in the type's
//! twin group, then in the default interfaces of a class page, then in the event (`[source]`)
//! interfaces of the classes implementing the type; enumeration and module pages may also name a
//! constant. The first page for a row wins. A page that links nowhere stays in the index, flagged
//! with the reason, and is searchable as help-only.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Statement, params};

use super::build::{LabelMapping, LabelRule, PageMatch, UnmatchReason, UnmatchedPage};
use super::error::DbError;
use super::text::{first_present, key, one_line, present, split_names};
use crate::help::{ApiKind, PageKind};
use crate::idl::{InterfaceKind, Library, TypeDef};

/// The stored name of an [`ApiKind`].
pub(crate) fn api_kind_name(kind: ApiKind) -> &'static str {
    match kind {
        ApiKind::Library => "library",
        ApiKind::MembersList => "members",
        ApiKind::Object => "object",
        ApiKind::Collection => "collection",
        ApiKind::Enumeration => "enumeration",
        ApiKind::Structure => "structure",
        ApiKind::Property => "property",
        ApiKind::Method => "method",
        ApiKind::Event => "event",
        ApiKind::Other => "other",
    }
}

/// For each type of `library`, the index of the type that names its group (itself when it has
/// no twin).
pub(crate) fn twin_groups(library: &Library) -> Vec<usize> {
    let types = &library.types;
    let mut canon: Vec<usize> = (0..types.len()).collect();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (index, ty) in types.iter().enumerate() {
        by_name.entry(ty.name().to_lowercase()).or_insert(index);
    }
    let mut assigned: HashSet<usize> = HashSet::new();
    // `dispinterface D { interface I; }`.
    for (index, ty) in types.iter().enumerate() {
        if let TypeDef::Interface(d) = ty
            && d.kind == InterfaceKind::Dispinterface
            && d.members.is_empty()
            && let Some(base) = &d.base
            && let Some(&target) = by_name.get(&base.to_lowercase())
            && target != index
            && matches!(types.get(target), Some(TypeDef::Interface(i)) if i.kind == InterfaceKind::Interface)
            && assigned.insert(target)
            && let Some(slot) = canon.get_mut(target)
        {
            *slot = index;
        }
    }
    // Shared members, by name: vtable declarations usually carry no dispatch ids.
    let member_keys = |ty: &TypeDef| -> HashSet<String> {
        match ty {
            TypeDef::Interface(i) => i.members.iter().map(|m| m.name.to_lowercase()).collect(),
            _ => HashSet::new(),
        }
    };
    let mut disp_keys: HashMap<usize, usize> = HashMap::new();
    let mut inverted: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, ty) in types.iter().enumerate() {
        if let TypeDef::Interface(d) = ty
            && d.kind == InterfaceKind::Dispinterface
        {
            let keys = member_keys(ty);
            disp_keys.insert(index, keys.len());
            for k in keys {
                inverted.entry(k).or_default().push(index);
            }
        }
    }
    for (index, ty) in types.iter().enumerate() {
        let TypeDef::Interface(i) = ty else { continue };
        if i.kind != InterfaceKind::Interface || assigned.contains(&index) {
            continue;
        }
        let keys = member_keys(ty);
        if keys.is_empty() {
            continue;
        }
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for k in &keys {
            for &d in inverted.get(k).map(Vec::as_slice).unwrap_or(&[]) {
                let count = shared.entry(d).or_insert(0);
                *count = count.saturating_add(1);
            }
        }
        let own = key(ty.name());
        let contained = |d: usize| -> usize {
            let name = types.get(d).map(|t| key(t.name())).unwrap_or_default();
            if !name.is_empty() && own.contains(&name) { name.len() } else { 0 }
        };
        let mut candidates: Vec<(usize, usize)> = shared
            .into_iter()
            .filter(|&(d, count)| {
                let d_len = disp_keys.get(&d).copied().unwrap_or(0);
                count.saturating_mul(5) >= d_len.saturating_mul(4)
                    && count.saturating_mul(2) >= keys.len()
            })
            .collect();
        // A dispinterface declared without members can only be paired by name.
        candidates.extend(
            disp_keys
                .iter()
                .filter(|&(&d, &len)| len == 0 && contained(d) > 0)
                .map(|(&d, _)| (d, 0)),
        );
        // Prefer the dispinterface whose name is the longest part of this interface's name
        // (`Thing` in `IThingAuto`), then the one sharing the most members. Without a name to go
        // by, only a single best by shared members counts: interfaces with the same few generic
        // members (collections) would otherwise pair at random.
        let named = candidates
            .iter()
            .copied()
            .filter(|&(d, _)| contained(d) > 0)
            .max_by_key(|&(d, count)| (contained(d), count, std::cmp::Reverse(d)));
        let best = named.or_else(|| {
            let top = candidates.iter().map(|&(_, count)| count).max()?;
            let mut at_top = candidates.iter().filter(|&&(_, count)| count == top);
            let first = *at_top.next()?;
            at_top.next().is_none().then_some(first)
        });
        if let Some((d, _)) = best
            && let Some(slot) = canon.get_mut(index)
        {
            *slot = d;
        }
    }
    canon
}

/// The groups (by canonical type index) a coclass of `library` lists as `[source]`.
pub(crate) fn event_groups(library: &Library, groups: &[usize]) -> HashSet<usize> {
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (index, ty) in library.types.iter().enumerate() {
        by_name.entry(ty.name().to_lowercase()).or_insert(index);
    }
    let mut out = HashSet::new();
    for ty in &library.types {
        let TypeDef::Coclass(c) = ty else { continue };
        for i in c.interfaces.iter().filter(|i| i.source) {
            if let Some(&index) = by_name.get(&i.name.to_lowercase()) {
                out.insert(groups.get(index).copied().unwrap_or(index));
            }
        }
    }
    out
}

/// What linking found, for the build report.
pub(crate) struct LinkOutcome {
    pub(crate) pages: Vec<(PageKind, PageMatch)>,
    pub(crate) unmatched: Vec<UnmatchedPage>,
    pub(crate) labels: Vec<LabelMapping>,
    pub(crate) twin_interfaces: u64,
}

struct TypeRow {
    id: i64,
    library_id: i64,
    name: String,
    kind: String,
    help: Option<String>,
    group_id: i64,
    doc_id: Option<i64>,
}

struct DocRow {
    id: i64,
    file_name: String,
    page_kind: String,
    label: String,
    type_name: Option<String>,
    member_name: Option<String>,
}

struct DocText {
    description: Option<String>,
    remarks: Option<String>,
    returns: Option<String>,
}

fn sql(context: &'static str) -> impl Fn(rusqlite::Error) -> DbError {
    move |e| DbError::sqlite(context)(e)
}

fn load_types(conn: &Connection) -> Result<Vec<TypeRow>, DbError> {
    let err = sql("read types");
    let mut stmt = conn
        .prepare(
            "SELECT id, library_id, name, kind, help_string, group_id, doc_id FROM types
             ORDER BY library_id, position",
        )
        .map_err(&err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TypeRow {
                id: r.get(0)?,
                library_id: r.get(1)?,
                name: r.get(2)?,
                kind: r.get(3)?,
                help: r.get(4)?,
                group_id: r.get::<_, Option<i64>>(5)?.unwrap_or(r.get(0)?),
                doc_id: r.get(6)?,
            })
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    Ok(rows)
}

/// Lookup tables over the signature rows.
struct Model {
    libraries: Vec<(i64, String)>,
    types: Vec<TypeRow>,
    type_by_lib_name: HashMap<(i64, String), usize>,
    type_by_name: HashMap<String, Vec<usize>>,
    members_by_group: HashMap<(i64, String), Vec<i64>>,
    /// Coclass type id -> (interface group id, is source), in listed order.
    coclass_groups: HashMap<i64, Vec<(i64, bool)>>,
    /// Interface group id -> the coclasses listing it as a non-source interface.
    classes_of_group: HashMap<i64, Vec<i64>>,
    enum_values: HashSet<(i64, String)>,
    constants: HashSet<(i64, String)>,
}

impl Model {
    fn load(conn: &Connection) -> Result<Self, DbError> {
        let err = sql("read the signatures");
        let libraries = conn
            .prepare("SELECT id, name FROM libraries ORDER BY id")
            .map_err(&err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(&err)?
            .collect::<Result<Vec<(i64, String)>, _>>()
            .map_err(&err)?;
        let types = load_types(conn)?;
        let mut type_by_lib_name = HashMap::new();
        let mut type_by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut index_of_id = HashMap::new();
        for (index, t) in types.iter().enumerate() {
            let lower = t.name.to_lowercase();
            type_by_lib_name.entry((t.library_id, lower.clone())).or_insert(index);
            type_by_name.entry(lower).or_default().push(index);
            index_of_id.insert(t.id, index);
        }
        let mut members_by_group: HashMap<(i64, String), Vec<i64>> = HashMap::new();
        let mut stmt = conn
            .prepare(
                "SELECT m.id, t.group_id, m.name FROM members m JOIN types t ON t.id = m.type_id
                 ORDER BY t.group_id, t.id <> t.group_id, t.position, m.position",
            )
            .map_err(&err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(&err)?;
        for row in rows {
            let (id, group, name) = row.map_err(&err)?;
            members_by_group.entry((group, name.to_lowercase())).or_default().push(id);
        }
        let mut coclass_groups: HashMap<i64, Vec<(i64, bool)>> = HashMap::new();
        let mut classes_of_group: HashMap<i64, Vec<i64>> = HashMap::new();
        let mut stmt = conn
            .prepare(
                "SELECT ci.type_id, t.library_id, ci.name, ci.is_source FROM coclass_interfaces ci
                 JOIN types t ON t.id = ci.type_id ORDER BY ci.type_id, ci.position",
            )
            .map_err(&err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })
            .map_err(&err)?;
        for row in rows {
            let (coclass, library, name, source) = row.map_err(&err)?;
            let Some(&index) = type_by_lib_name.get(&(library, name.to_lowercase())) else {
                continue;
            };
            let Some(t) = types.get(index) else { continue };
            coclass_groups.entry(coclass).or_default().push((t.group_id, source));
            if !source {
                classes_of_group.entry(t.group_id).or_default().push(coclass);
            }
        }
        let enum_values = conn
            .prepare("SELECT type_id, name FROM enum_values")
            .map_err(&err)?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?.to_lowercase())))
            .map_err(&err)?
            .collect::<Result<HashSet<_>, _>>()
            .map_err(&err)?;
        let constants = conn
            .prepare("SELECT type_id, name FROM constants")
            .map_err(&err)?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?.to_lowercase())))
            .map_err(&err)?
            .collect::<Result<HashSet<_>, _>>()
            .map_err(&err)?;
        Ok(Self {
            libraries,
            types,
            type_by_lib_name,
            type_by_name,
            members_by_group,
            coclass_groups,
            classes_of_group,
            enum_values,
            constants,
        })
    }

    fn library_name(&self, id: i64) -> Option<&str> {
        self.libraries.iter().find(|(i, _)| *i == id).map(|(_, n)| n.as_str())
    }

    /// The type a page names: in the mapped library, else the only library defining the name.
    fn resolve_type(&self, library: Option<i64>, type_name: &str) -> Option<&TypeRow> {
        let lower = type_name.to_lowercase();
        if let Some(lib) = library
            && let Some(&index) = self.type_by_lib_name.get(&(lib, lower.clone()))
        {
            return self.types.get(index);
        }
        match self.type_by_name.get(&lower).map(Vec::as_slice) {
            Some([only]) => self.types.get(*only),
            _ => None,
        }
    }

    /// The groups a member page of type `t` may document a member of, in order of preference.
    fn member_groups(&self, t: &TypeRow) -> Vec<i64> {
        let mut out = vec![t.group_id];
        let push = |g: i64, out: &mut Vec<i64>| {
            if !out.contains(&g) {
                out.push(g);
            }
        };
        if let Some(listed) = self.coclass_groups.get(&t.id) {
            for &(g, source) in listed {
                if !source {
                    push(g, &mut out);
                }
            }
            for &(g, source) in listed {
                if source {
                    push(g, &mut out);
                }
            }
        }
        for coclass in self.classes_of_group.get(&t.group_id).map(Vec::as_slice).unwrap_or(&[]) {
            for &(g, source) in self.coclass_groups.get(coclass).map(Vec::as_slice).unwrap_or(&[]) {
                if source {
                    push(g, &mut out);
                }
            }
        }
        out
    }
}

/// Map each help label to a library (see the module docs).
fn map_labels(model: &Model, docs: &[DocRow]) -> (Vec<LabelMapping>, HashMap<String, i64>) {
    let mut labels: Vec<String> = Vec::new();
    let mut type_names: HashMap<String, HashSet<String>> = HashMap::new();
    for doc in docs {
        let lower = doc.label.to_lowercase();
        if lower.is_empty() {
            continue;
        }
        if !type_names.contains_key(&lower) {
            labels.push(doc.label.clone());
        }
        let names = type_names.entry(lower).or_default();
        if let Some(t) = &doc.type_name {
            names.insert(t.to_lowercase());
        }
    }
    labels.sort_by_key(|l| l.to_lowercase());
    let by_name: HashMap<String, i64> =
        model.libraries.iter().rev().map(|(id, n)| (n.to_lowercase(), *id)).collect();
    let mut map: HashMap<String, i64> = HashMap::new();
    for label in &labels {
        if let Some(&id) = by_name.get(&label.to_lowercase()) {
            map.insert(label.to_lowercase(), id);
        }
    }
    let claimed: HashSet<i64> = map.values().copied().collect();
    let mut out = Vec::new();
    for label in labels {
        let lower = label.to_lowercase();
        if let Some(&id) = map.get(&lower) {
            let library = model.library_name(id).map(str::to_owned);
            out.push(LabelMapping { label, library, rule: LabelRule::SameName });
            continue;
        }
        let names = type_names.get(&lower);
        let mut scores: Vec<(u64, i64)> = model
            .libraries
            .iter()
            .filter(|(id, _)| !claimed.contains(id))
            .map(|(id, _)| {
                let shared = names.map_or(0, |names| {
                    names
                        .iter()
                        .filter(|n| model.type_by_lib_name.contains_key(&(*id, (*n).clone())))
                        .count()
                });
                (u64::try_from(shared).unwrap_or(0), *id)
            })
            .filter(|(shared, _)| *shared > 0)
            .collect();
        scores.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let chosen = match scores.as_slice() {
            [(best, id)] => Some((*best, *id)),
            [(best, id), (second, _), ..] if best > second => Some((*best, *id)),
            _ => None,
        };
        match chosen {
            Some((shared_types, id)) => {
                map.insert(lower, id);
                let library = model.library_name(id).map(str::to_owned);
                out.push(LabelMapping {
                    label,
                    library,
                    rule: LabelRule::TypeOverlap { shared_types },
                });
            }
            None => out.push(LabelMapping { label, library: None, rule: LabelRule::Unmapped }),
        }
    }
    (out, map)
}

fn page_kind_of(name: &str) -> PageKind {
    match name {
        "library" => PageKind::Library,
        "type" => PageKind::Type,
        "members" => PageKind::Members,
        "member" => PageKind::Member,
        _ => PageKind::Topic,
    }
}

/// Link pages, fill derived columns and build the search index. Runs inside the build
/// transaction.
pub(crate) fn link_and_index(conn: &Connection) -> Result<LinkOutcome, DbError> {
    let model = Model::load(conn)?;
    let err = sql("read help pages");
    let docs = conn
        .prepare(
            "SELECT id, file_name, page_kind, label, type_name, member_name FROM docs
             ORDER BY file_name, id",
        )
        .map_err(&err)?
        .query_map([], |r| {
            Ok(DocRow {
                id: r.get(0)?,
                file_name: r.get(1)?,
                page_kind: r.get(2)?,
                label: r.get(3)?,
                type_name: r.get(4)?,
                member_name: r.get(5)?,
            })
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    let (labels, label_map) = map_labels(&model, &docs);

    let werr = sql("link help pages");
    let mut set_lib_doc = conn
        .prepare("UPDATE libraries SET doc_id = ?1, help_label = coalesce(help_label, ?2) WHERE id = ?3 AND doc_id IS NULL")
        .map_err(&werr)?;
    let mut set_label = conn
        .prepare("UPDATE libraries SET help_label = ?1 WHERE id = ?2 AND help_label IS NULL")
        .map_err(&werr)?;
    let mut set_type_doc = conn
        .prepare("UPDATE types SET doc_id = ?1 WHERE id = ?2 AND doc_id IS NULL")
        .map_err(&werr)?;
    let mut set_member_doc = conn
        .prepare("UPDATE members SET doc_id = ?1 WHERE id = ?2 AND doc_id IS NULL")
        .map_err(&werr)?;
    let mut set_doc = conn
        .prepare("UPDATE docs SET matched = ?1, match_note = ?2 WHERE id = ?3")
        .map_err(&werr)?;
    for mapping in &labels {
        if let Some(&id) = label_map.get(&mapping.label.to_lowercase()) {
            set_label.execute(params![mapping.label, id]).map_err(&werr)?;
        }
    }

    let mut counts: Vec<(PageKind, PageMatch)> =
        [PageKind::Library, PageKind::Type, PageKind::Members, PageKind::Member]
            .into_iter()
            .map(|k| (k, PageMatch::default()))
            .collect();
    let mut unmatched = Vec::new();
    for doc in &docs {
        let kind = page_kind_of(&doc.page_kind);
        let library = label_map.get(&doc.label.to_lowercase()).copied();
        let outcome: Result<(), UnmatchReason> = match kind {
            PageKind::Library => match library {
                Some(lib) => {
                    set_lib_doc.execute(params![doc.id, doc.label, lib]).map_err(&werr)?;
                    Ok(())
                }
                None => Err(UnmatchReason::NoLibrary),
            },
            PageKind::Type | PageKind::Members | PageKind::Member => {
                let type_name = doc.type_name.as_deref().unwrap_or("");
                match model.resolve_type(library, type_name) {
                    None if library.is_none() => Err(UnmatchReason::NoLibrary),
                    None => Err(UnmatchReason::NoType),
                    Some(t) => match kind {
                        PageKind::Type => {
                            set_type_doc.execute(params![doc.id, t.id]).map_err(&werr)?;
                            if t.group_id != t.id {
                                set_type_doc.execute(params![doc.id, t.group_id]).map_err(&werr)?;
                            }
                            Ok(())
                        }
                        PageKind::Member => {
                            let member = doc.member_name.as_deref().unwrap_or("").to_lowercase();
                            link_member(&model, t, &member, doc.id, &mut set_member_doc)?
                        }
                        _ => Ok(()),
                    },
                }
            }
            PageKind::Topic => Err(UnmatchReason::NoType),
        };
        let slot = counts.iter_mut().find(|(k, _)| *k == kind).map(|(_, m)| m);
        match outcome {
            Ok(()) => {
                set_doc.execute(params![1, Option::<&str>::None, doc.id]).map_err(&werr)?;
                if let Some(m) = slot {
                    m.matched = m.matched.saturating_add(1);
                }
            }
            Err(reason) => {
                set_doc.execute(params![0, reason.as_str(), doc.id]).map_err(&werr)?;
                if let Some(m) = slot {
                    m.unmatched = m.unmatched.saturating_add(1);
                }
                unmatched.push(UnmatchedPage { file_name: doc.file_name.clone(), kind, reason });
            }
        }
    }

    // Enum value descriptions: the IDL help string, else the constant's row on the enum's page.
    conn.execute_batch(
        "UPDATE enum_values SET description = coalesce(help_string, (
             SELECT dc.description FROM doc_constants dc JOIN types t ON t.doc_id = dc.doc_id
             WHERE t.id = enum_values.type_id AND dc.name = enum_values.name
               AND dc.description IS NOT NULL
             LIMIT 1));
         UPDATE topics SET title = coalesce(
             (SELECT toc.title FROM toc WHERE toc.local = topics.file_name AND toc.title <> ''
              ORDER BY toc.id LIMIT 1),
             topics.topic_id)
         WHERE title = '';",
    )
    .map_err(sql("derive descriptions"))?;

    build_items(conn, &model, &label_map)?;

    let twin_interfaces =
        model.types.iter().filter(|t| t.kind == "interface" && t.group_id != t.id).count();
    Ok(LinkOutcome {
        pages: counts,
        unmatched,
        labels,
        twin_interfaces: u64::try_from(twin_interfaces).unwrap_or(0),
    })
}

fn link_member(
    model: &Model,
    t: &TypeRow,
    member: &str,
    doc_id: i64,
    set_member_doc: &mut Statement<'_>,
) -> Result<Result<(), UnmatchReason>, DbError> {
    for group in model.member_groups(t) {
        if let Some(ids) = model.members_by_group.get(&(group, member.to_owned())) {
            for id in ids {
                set_member_doc.execute(params![doc_id, id]).map_err(sql("link a member page"))?;
            }
            return Ok(Ok(()));
        }
    }
    let key = (t.id, member.to_owned());
    if model.enum_values.contains(&key) || model.constants.contains(&key) {
        return Ok(Ok(()));
    }
    Ok(Err(UnmatchReason::NoMember))
}

/// Search item kinds, as stored in `items.kind`.
pub(crate) const ITEM_TYPE: i64 = 0;
pub(crate) const ITEM_MEMBER: i64 = 1;
pub(crate) const ITEM_ENUM: i64 = 2;
pub(crate) const ITEM_ENUM_VALUE: i64 = 3;
pub(crate) const ITEM_TOPIC: i64 = 4;
pub(crate) const ITEM_SAMPLE: i64 = 5;

struct Item<'a> {
    kind: i64,
    ref_id: i64,
    help_only: bool,
    library_id: Option<i64>,
    library: Option<&'a str>,
    name: &'a str,
    qualified: String,
    name_keys: String,
    qual_key: String,
    signature: Option<&'a str>,
    summary: Option<String>,
    fts_name: String,
    fts_words: String,
    fts_owner: String,
    fts_prose: String,
}

struct ItemWriter<'c> {
    conn: &'c Connection,
    item: Statement<'c>,
    fts: Statement<'c>,
}

impl<'c> ItemWriter<'c> {
    fn new(conn: &'c Connection) -> Result<Self, DbError> {
        let err = sql("prepare the search index");
        Ok(Self {
            conn,
            item: conn
                .prepare(
                    "INSERT INTO items (kind, ref_id, help_only, library_id, library, name,
                         qualified, name_keys, qual_key, signature, summary)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .map_err(&err)?,
            fts: conn
                .prepare(
                    "INSERT INTO search (rowid, name, words, owner, prose)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .map_err(&err)?,
        })
    }

    fn add(&mut self, item: &Item<'_>) -> Result<(), DbError> {
        let err = sql("write the search index");
        self.item
            .execute(params![
                item.kind,
                item.ref_id,
                item.help_only,
                item.library_id,
                item.library,
                item.name,
                item.qualified,
                item.name_keys,
                item.qual_key,
                item.signature,
                item.summary,
            ])
            .map_err(&err)?;
        let rowid = self.conn.last_insert_rowid();
        self.fts
            .execute(params![rowid, item.fts_name, item.fts_words, item.fts_owner, item.fts_prose])
            .map_err(&err)?;
        Ok(())
    }
}

/// `' key1 key2 '`: the identifier keys of `names`, space-padded so a query can test whole keys
/// and key prefixes with `instr`.
fn keys<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::from(" ");
    for name in names {
        let k = key(name);
        if !k.is_empty() && !out.contains(&format!(" {k} ")) {
            out.push_str(&k);
            out.push(' ');
        }
    }
    out
}

fn join_present(texts: &[Option<&str>]) -> String {
    texts.iter().filter_map(|t| present(*t)).collect::<Vec<_>>().join("\n")
}

fn build_items(
    conn: &Connection,
    model: &Model,
    label_map: &HashMap<String, i64>,
) -> Result<(), DbError> {
    let err = sql("read rows for the search index");
    let doc_texts: HashMap<i64, DocText> = conn
        .prepare("SELECT id, description, remarks, returns FROM docs")
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                DocText { description: r.get(1)?, remarks: r.get(2)?, returns: r.get(3)? },
            ))
        })
        .map_err(&err)?
        .collect::<Result<_, _>>()
        .map_err(&err)?;
    let param_texts: HashMap<i64, String> = conn
        .prepare(
            "SELECT doc_id, group_concat(description, ' ') FROM doc_params
             WHERE description IS NOT NULL GROUP BY doc_id",
        )
        .map_err(&err)?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(&err)?
        .collect::<Result<_, _>>()
        .map_err(&err)?;
    let doc = |id: Option<i64>| id.and_then(|id| doc_texts.get(&id));
    let mut writer = ItemWriter::new(conn)?;

    // Groups: canonical type id -> names, canonical first.
    let mut group_names: HashMap<i64, Vec<&str>> = HashMap::new();
    let mut group_help: HashMap<i64, Vec<&str>> = HashMap::new();
    for t in &model.types {
        let names = group_names.entry(t.group_id).or_default();
        if t.id == t.group_id {
            names.insert(0, &t.name);
        } else {
            names.push(&t.name);
        }
        if let Some(h) = present(t.help.as_deref()) {
            group_help.entry(t.group_id).or_default().push(h);
        }
    }
    let type_by_id: HashMap<i64, &TypeRow> = model.types.iter().map(|t| (t.id, t)).collect();

    // Types.
    for t in model.types.iter().filter(|t| t.id == t.group_id) {
        let library = model.library_name(t.library_id);
        let names = group_names.get(&t.id).cloned().unwrap_or_default();
        let d = doc(t.doc_id);
        let helps = group_help.get(&t.id).cloned().unwrap_or_default();
        let mut summary_sources = vec![d.and_then(|d| d.description.as_deref())];
        summary_sources.extend(helps.iter().map(|h| Some(*h)));
        let summary = first_present(&summary_sources).map(one_line);
        let mut prose_parts: Vec<Option<&str>> = helps.iter().map(|h| Some(*h)).collect();
        prose_parts.push(d.and_then(|d| d.description.as_deref()));
        prose_parts.push(d.and_then(|d| d.remarks.as_deref()));
        writer.add(&Item {
            kind: if t.kind == "enum" { ITEM_ENUM } else { ITEM_TYPE },
            ref_id: t.id,
            help_only: false,
            library_id: Some(t.library_id),
            library,
            name: &t.name,
            qualified: t.name.clone(),
            name_keys: keys(names.iter().copied()),
            qual_key: format!("{}.{}", key(library.unwrap_or("")), key(&t.name)),
            signature: None,
            summary,
            fts_name: names.join(" "),
            fts_words: split_names(names.iter().copied()),
            fts_owner: library.unwrap_or("").to_owned(),
            fts_prose: join_present(&prose_parts),
        })?;
    }

    // Members: one item per (group, name).
    let mut stmt = conn
        .prepare(
            "SELECT m.id, m.type_id, m.name, m.signature, m.help_string, m.doc_id, t.group_id
             FROM members m JOIN types t ON t.id = m.type_id
             ORDER BY t.group_id, t.id <> t.group_id, t.position, m.position",
        )
        .map_err(&err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<i64>>(5)?,
                r.get::<_, i64>(6)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    for (id, name, signature, help, doc_id, group) in &rows {
        if !seen.insert((*group, name.to_lowercase())) {
            continue;
        }
        let Some(canonical) = type_by_id.get(group) else { continue };
        let library = model.library_name(canonical.library_id);
        let d = doc(*doc_id);
        let description = d.and_then(|d| d.description.as_deref());
        let summary = first_present(&[description, help.as_deref()]).map(one_line);
        let params = doc_id.and_then(|i| param_texts.get(&i)).map(String::as_str);
        let owners = group_names.get(group).cloned().unwrap_or_default();
        writer.add(&Item {
            kind: ITEM_MEMBER,
            ref_id: *id,
            help_only: false,
            library_id: Some(canonical.library_id),
            library,
            name,
            qualified: format!("{}.{name}", canonical.name),
            name_keys: keys([name.as_str()]),
            qual_key: format!("{}.{}", key(&canonical.name), key(name)),
            signature: Some(signature),
            summary,
            fts_name: name.clone(),
            fts_words: split_names([name.as_str()]),
            fts_owner: owners.join(" "),
            fts_prose: join_present(&[
                help.as_deref(),
                description,
                d.and_then(|d| d.remarks.as_deref()),
                d.and_then(|d| d.returns.as_deref()),
                params,
            ]),
        })?;
    }

    // Module constants, as members of their module.
    let rows = conn
        .prepare(
            "SELECT c.id, c.name, c.type_text, c.value, t.name, t.library_id FROM constants c
             JOIN types t ON t.id = c.type_id ORDER BY t.id, c.position",
        )
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    for (id, name, ty, value, module, library_id) in &rows {
        let signature = super::query::constant_signature(name, ty, value);
        writer.add(&Item {
            kind: ITEM_MEMBER,
            ref_id: *id,
            help_only: false,
            library_id: Some(*library_id),
            library: model.library_name(*library_id),
            name,
            qualified: format!("{module}.{name}"),
            name_keys: keys([name.as_str()]),
            qual_key: format!("{}.{}", key(module), key(name)),
            signature: Some(&signature),
            summary: None,
            fts_name: name.clone(),
            fts_words: split_names([name.as_str()]),
            fts_owner: module.clone(),
            fts_prose: String::new(),
        })?;
    }

    // Enum values.
    let rows = conn
        .prepare(
            "SELECT v.id, v.name, v.value, v.description, t.name, t.library_id FROM enum_values v
             JOIN types t ON t.id = v.type_id ORDER BY t.id, v.position",
        )
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    for (id, name, value, description, owner, library_id) in &rows {
        let signature = format!("{name} = {value}");
        writer.add(&Item {
            kind: ITEM_ENUM_VALUE,
            ref_id: *id,
            help_only: false,
            library_id: Some(*library_id),
            library: model.library_name(*library_id),
            name,
            qualified: format!("{owner}.{name}"),
            name_keys: keys([name.as_str()]),
            qual_key: format!("{}.{}", key(owner), key(name)),
            signature: Some(&signature),
            summary: present(description.as_deref()).map(one_line),
            fts_name: name.clone(),
            fts_words: split_names([name.as_str()]),
            fts_owner: owner.clone(),
            fts_prose: description.clone().unwrap_or_default(),
        })?;
    }

    // Topics.
    let rows = conn
        .prepare("SELECT id, topic_id, title, body FROM topics ORDER BY id")
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    for (id, topic_id, title, body) in &rows {
        writer.add(&Item {
            kind: ITEM_TOPIC,
            ref_id: *id,
            help_only: false,
            library_id: None,
            library: None,
            name: title,
            qualified: topic_id.clone(),
            name_keys: keys([title.as_str(), topic_id.as_str()]),
            qual_key: key(topic_id),
            signature: None,
            summary: present(Some(body)).map(one_line),
            fts_name: title.clone(),
            fts_words: split_names([topic_id.as_str()]),
            fts_owner: String::new(),
            fts_prose: body.clone(),
        })?;
    }

    // Samples.
    let rows = conn
        .prepare("SELECT id, sample_id, language, project, path, source FROM samples ORDER BY id")
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    for (id, sample_id, language, project, path, source) in &rows {
        let file = path.rsplit('/').next().unwrap_or(path);
        let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
        let language =
            crate::help::SampleLanguage::from_tag(language).map_or("unknown", |l| l.label());
        let what = if sample_id.starts_with(super::SAMPLE_PROGRAMS_PREFIX) {
            "sample program"
        } else {
            "sample"
        };
        writer.add(&Item {
            kind: ITEM_SAMPLE,
            ref_id: *id,
            help_only: false,
            library_id: None,
            library: None,
            name: file,
            qualified: sample_id.clone(),
            name_keys: keys([stem, file]),
            qual_key: format!("{}.{}", key(project), key(stem)),
            signature: None,
            summary: Some(format!("{language} {what}, project {project}")),
            fts_name: format!("{project} {path}"),
            fts_words: split_names(
                project.split(|c: char| !c.is_alphanumeric()).chain(path.split(['/', '.'])),
            ),
            fts_owner: String::new(),
            fts_prose: source.clone(),
        })?;
    }

    // Help-only pages: type and member pages that link to no signature.
    let rows = conn
        .prepare(
            "SELECT id, page_kind, api_kind, label, type_name, member_name FROM docs
             WHERE matched = 0 AND page_kind IN ('type', 'member') ORDER BY file_name, id",
        )
        .map_err(&err)?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })
        .map_err(&err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(&err)?;
    for (id, page_kind, api_kind, label, type_name, member_name) in &rows {
        let library_id = label_map.get(&label.to_lowercase()).copied();
        let library = library_id.and_then(|i| model.library_name(i)).unwrap_or(label);
        let type_name = type_name.as_deref().unwrap_or("");
        let d = doc_texts.get(id);
        let description = d.and_then(|d| d.description.as_deref());
        let prose = join_present(&[
            description,
            d.and_then(|d| d.remarks.as_deref()),
            d.and_then(|d| d.returns.as_deref()),
            param_texts.get(id).map(String::as_str),
        ]);
        let item = if page_kind == "member" {
            let member = member_name.as_deref().unwrap_or("");
            Item {
                kind: ITEM_MEMBER,
                ref_id: *id,
                help_only: true,
                library_id,
                library: Some(library),
                name: member,
                qualified: format!("{type_name}.{member}"),
                name_keys: keys([member]),
                qual_key: format!("{}.{}", key(type_name), key(member)),
                signature: None,
                summary: description.map(one_line),
                fts_name: member.to_owned(),
                fts_words: split_names([member]),
                fts_owner: type_name.to_owned(),
                fts_prose: prose,
            }
        } else {
            Item {
                kind: if api_kind == "enumeration" { ITEM_ENUM } else { ITEM_TYPE },
                ref_id: *id,
                help_only: true,
                library_id,
                library: Some(library),
                name: type_name,
                qualified: type_name.to_owned(),
                name_keys: keys([type_name]),
                qual_key: format!("{}.{}", key(library), key(type_name)),
                signature: None,
                summary: description.map(one_line),
                fts_name: type_name.to_owned(),
                fts_words: split_names([type_name]),
                fts_owner: library.to_owned(),
                fts_prose: prose,
            }
        };
        writer.add(&item)?;
    }
    Ok(())
}
