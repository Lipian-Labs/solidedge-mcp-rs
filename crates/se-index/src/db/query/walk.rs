// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Index::walk_dispatchable`]: every member a late-bound call can address, for reports that
//! count the API rather than look one member up.
//!
//! A twin group is dispatchable when it holds a dispinterface or an interface flagged `dual`:
//! only those answer `IDispatch`, and a live object's type information names one of them. Each
//! group is walked once, through its head (the type [`Index::member`] answers through), and
//! each member name once per group, resolved by the same lookup [`Index::member`] runs, so a
//! property and its accessors count once and a twin's copy of a member is not counted again.
//! Events count with the event interface that declares them, not again with the classes that
//! fire them.
//!
//! A help page of a member the signatures lack is visited with the group whose type it names
//! (as [`Index::member`] falls back to such pages). Plain vtable interfaces and help pages of
//! types the signatures lack are counted, not visited ([`WalkSkipped`]).

use std::collections::HashSet;

use rusqlite::params;

use super::{HelpOnlyDoc, Index, MemberDetail, TypeRow};
use crate::db::build::TYPE_DUAL;
use crate::db::error::DbError;

/// What [`Index::walk_dispatchable`] counted but did not visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WalkSkipped {
    /// Interface groups that are not dispatchable: no dispinterface and no `dual` interface.
    pub plain_interfaces: u64,
    /// Their members, each name once per group.
    pub plain_members: u64,
    /// Help pages of members whose type is not a dispatchable type of the index.
    pub help_only_elsewhere: u64,
}

/// The heads of interface groups, with whether the group is dispatchable.
const HEADS_SQL: &str = "SELECT h.id, EXISTS (SELECT 1 FROM types t
        WHERE coalesce(t.group_id, t.id) = h.id
          AND (t.kind = 'dispinterface' OR (t.kind = 'interface' AND (t.flags & ?1) <> 0)))
    FROM types h
    WHERE coalesce(h.group_id, h.id) = h.id AND h.kind IN ('interface', 'dispinterface')
    ORDER BY h.library_id, h.position";

/// The member names of a group, each once (names compare ignoring case).
const NAMES_SQL: &str = "SELECT m.name FROM members m JOIN types t ON t.id = m.type_id
    WHERE coalesce(t.group_id, t.id) = ?1 GROUP BY m.name ORDER BY min(m.id)";

/// How many member names a group has.
const NAME_COUNT_SQL: &str = "SELECT count(DISTINCT m.name) FROM members m
    JOIN types t ON t.id = m.type_id WHERE coalesce(t.group_id, t.id) = ?1";

/// The unmatched member pages naming a type of a group, in its library, for members the group
/// does not declare.
const HELP_ONLY_SQL: &str = "SELECT d.id, d.page_kind, d.api_kind, coalesce(l.name, d.label),
        d.type_name, d.member_name, d.access
    FROM docs d LEFT JOIN libraries l ON l.help_label = d.label
    WHERE d.matched = 0 AND d.page_kind = 'member' AND d.member_name IS NOT NULL
      AND d.type_name IN (SELECT t.name FROM types t WHERE coalesce(t.group_id, t.id) = ?1)
      AND (d.label = ?2 OR l.name = ?2)
      AND NOT EXISTS (SELECT 1 FROM members m JOIN types t ON t.id = m.type_id
          WHERE coalesce(t.group_id, t.id) = ?1 AND m.name = d.member_name)
    ORDER BY d.file_name, d.id";

/// How many member pages are not linked to a signature.
const UNMATCHED_SQL: &str =
    "SELECT count(*) FROM docs WHERE matched = 0 AND page_kind = 'member'";

fn to_count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl Index {
    /// Visits every member of every dispatchable type once, as [`Index::member`] answers for
    /// it (see the module docs for what counts), in library and declaration order.
    ///
    /// # Errors
    ///
    /// The first error of `visit`, or [`DbError::Sqlite`] (converted) when the database cannot
    /// be read; the walk stops there.
    pub fn walk_dispatchable<E: From<DbError>>(
        &self,
        visit: &mut dyn FnMut(&MemberDetail) -> Result<(), E>,
    ) -> Result<WalkSkipped, E> {
        let mut skipped = WalkSkipped::default();
        let mut attached: u64 = 0;
        for (head, dispatchable) in self.group_heads()? {
            if !dispatchable {
                skipped.plain_interfaces = skipped.plain_interfaces.saturating_add(1);
                let members = self.name_count(head)?;
                skipped.plain_members = skipped.plain_members.saturating_add(members);
                continue;
            }
            let Some(t) = self.type_by_id(head)? else { continue };
            for name in self.member_names(head)? {
                if let Some(detail) = self.member_of(&t, &name)? {
                    visit(&detail)?;
                }
            }
            let (pages, details) = self.attached_help_only(&t)?;
            attached = attached.saturating_add(pages);
            for detail in &details {
                visit(detail)?;
            }
        }
        skipped.help_only_elsewhere = self.unmatched_member_pages()?.saturating_sub(attached);
        Ok(skipped)
    }

    /// The heads of interface groups and whether each is dispatchable.
    fn group_heads(&self) -> Result<Vec<(i64, bool)>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(HEADS_SQL)
            .map_err(err("list dispatchable types"))?
            .query_map([TYPE_DUAL], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err("list dispatchable types"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("list dispatchable types"))
    }

    fn member_names(&self, group: i64) -> Result<Vec<String>, DbError> {
        let err = DbError::sqlite;
        self.conn
            .prepare_cached(NAMES_SQL)
            .map_err(err("list members"))?
            .query_map([group], |r| r.get(0))
            .map_err(err("list members"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("list members"))
    }

    fn name_count(&self, group: i64) -> Result<u64, DbError> {
        self.conn
            .prepare_cached(NAME_COUNT_SQL)
            .and_then(|mut s| s.query_row([group], |r| r.get::<_, i64>(0)))
            .map(|n| u64::try_from(n).unwrap_or(0))
            .map_err(DbError::sqlite("count members"))
    }

    fn unmatched_member_pages(&self) -> Result<u64, DbError> {
        self.conn
            .query_row(UNMATCHED_SQL, [], |r| r.get::<_, i64>(0))
            .map(|n| u64::try_from(n).unwrap_or(0))
            .map_err(DbError::sqlite("count help pages"))
    }

    /// The help-only members of group `t`, each name once, and how many pages named them.
    fn attached_help_only(&self, t: &TypeRow) -> Result<(u64, Vec<MemberDetail>), DbError> {
        let err = DbError::sqlite;
        let docs = self
            .conn
            .prepare_cached(HELP_ONLY_SQL)
            .map_err(err("list help-only members"))?
            .query_map(params![t.id, t.library], |r| {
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
            .map_err(err("list help-only members"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err("list help-only members"))?;
        let mut seen = HashSet::new();
        let mut details = Vec::new();
        for doc in &docs {
            let name = doc.member.as_deref().unwrap_or_default().to_lowercase();
            if seen.insert(name) {
                details.push(self.help_only_member(doc)?);
            }
        }
        Ok((to_count(docs.len()), details))
    }
}
