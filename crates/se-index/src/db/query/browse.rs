// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Index::browse_types`]: the types of the index as one list, narrowed by a piece of a name,
//! for tools that show the index rather than look one name up.
//!
//! Each twin group is listed once, under the name [`Index::type_by_name`] answers with (the
//! dispinterface's). A piece of text keeps the groups in which a type name, a member name, an
//! enumeration value or a module constant contains it, ignoring case. Types known only from
//! help pages are not listed.

use rusqlite::Row;

use super::{Index, TypeKind, check_len};
use crate::db::MAX_NAME_BYTES;
use crate::db::error::DbError;

/// One type in the list of [`Index::browse_types`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeEntry {
    /// The library.
    pub library: String,
    /// The name of the type (for twins, the dispinterface's name).
    pub name: String,
    /// What it is.
    pub kind: TypeKind,
    /// The text was found in the name of the type or of its twin; `false` when only a member,
    /// an enumeration value or a constant of the type holds it. `true` without a text.
    pub name_matched: bool,
}

/// Every group head, by name.
const ALL_SQL: &str = "SELECT l.name, h.name, h.kind, 0
    FROM types h JOIN libraries l ON l.id = h.library_id
    WHERE coalesce(h.group_id, h.id) = h.id
    ORDER BY h.name, l.name";

/// The tier of a hit in a member, value or constant name; type-name hits are below it.
const MEMBER_TIER: i64 = 3;

/// The group heads holding the text `?1` (lower case): tier 0 a type of that name, 1 a type
/// name starting with it, 2 a type name containing it, 3 (`?2`) a member, value or constant.
const MATCHING_SQL: &str = "WITH hit(head, tier) AS (
        SELECT coalesce(t.group_id, t.id),
               CASE WHEN lower(t.name) = ?1 THEN 0
                    WHEN instr(lower(t.name), ?1) = 1 THEN 1
                    ELSE 2 END
        FROM types t WHERE instr(lower(t.name), ?1) > 0
        UNION ALL
        SELECT coalesce(t.group_id, t.id), ?2 FROM members m JOIN types t ON t.id = m.type_id
        WHERE instr(lower(m.name), ?1) > 0
        UNION ALL
        SELECT type_id, ?2 FROM enum_values WHERE instr(lower(name), ?1) > 0
        UNION ALL
        SELECT type_id, ?2 FROM constants WHERE instr(lower(name), ?1) > 0)
    SELECT l.name, h.name, h.kind, min(hit.tier)
    FROM hit JOIN types h ON h.id = hit.head JOIN libraries l ON l.id = h.library_id
    GROUP BY h.id
    ORDER BY min(hit.tier), h.name, l.name";

fn entry(r: &Row<'_>) -> rusqlite::Result<TypeEntry> {
    let kind: String = r.get(2)?;
    let tier: i64 = r.get(3)?;
    Ok(TypeEntry {
        library: r.get(0)?,
        name: r.get(1)?,
        kind: TypeKind::parse(&kind),
        name_matched: tier < MEMBER_TIER,
    })
}

impl Index {
    /// The types of the index, each twin group once. With an empty `text` (after trimming),
    /// every type, ordered by name. Otherwise the types in which a type name, a member name, an
    /// enumeration value or a module constant contains `text`, ignoring the case of ASCII
    /// letters: a type of exactly that name first, then names starting with it, names
    /// containing it, and last the types where only a member, value or constant holds it
    /// ([`TypeEntry::name_matched`] `false`).
    ///
    /// The whole list is returned: it is one row per type, and an index holds a few thousand.
    ///
    /// # Errors
    ///
    /// [`DbError::InputTooLong`] when `text` is over [`MAX_NAME_BYTES`]; [`DbError::Sqlite`]
    /// when the database cannot be read.
    pub fn browse_types(&self, text: &str) -> Result<Vec<TypeEntry>, DbError> {
        check_len("search text", text, MAX_NAME_BYTES)?;
        let needle = text.trim().to_ascii_lowercase();
        let err = DbError::sqlite;
        let rows = if needle.is_empty() {
            self.conn
                .prepare_cached(ALL_SQL)
                .map_err(err("list types"))?
                .query_map([], entry)
                .map_err(err("list types"))?
                .collect::<Result<Vec<_>, _>>()
        } else {
            self.conn
                .prepare_cached(MATCHING_SQL)
                .map_err(err("list types"))?
                .query_map(rusqlite::params![needle, MEMBER_TIER], entry)
                .map_err(err("list types"))?
                .collect::<Result<Vec<_>, _>>()
        };
        rows.map_err(err("list types"))
    }
}
