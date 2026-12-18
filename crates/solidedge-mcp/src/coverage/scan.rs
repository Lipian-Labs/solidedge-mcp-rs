// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`scan`]: reads the API index and judges every member a generic call can address
//! ([`Index::walk_dispatchable`]), looking the named types of each member's parameters up as
//! the tools do ([`kind_of_types`], [`resolve_named`]), with each name read once.

use std::collections::HashMap;

use se_index::db::{DbError, Index, MemberDetail};

use super::tally::{Provenance, Tally};
use super::verdict::verdict;
use crate::backend::generic::signature::{self, NamedKind, NamedKinds};
use crate::live::generic::check::{kind_of_types, resolve_named};

/// The kinds of named types already looked up, by name in lower case.
#[derive(Debug, Default)]
struct KindCache(HashMap<String, NamedKind>);

impl KindCache {
    /// The kind of `name`, read from `index` the first time.
    fn kind(&mut self, index: &Index, name: &str) -> Result<NamedKind, DbError> {
        let key = name.to_ascii_lowercase();
        if let Some(kind) = self.0.get(&key) {
            return Ok(kind.clone());
        }
        let kind = kind_of_types(&index.type_by_name(name, None)?);
        self.0.insert(key, kind.clone());
        Ok(kind)
    }

    /// The kinds of the named types the parameters of `detail` use.
    fn named(&mut self, index: &Index, detail: &MemberDetail) -> Result<NamedKinds, DbError> {
        resolve_named(signature::named_types(detail), &mut |name| self.kind(index, name))
    }
}

/// The tally of every member of every dispatchable type in `index`.
///
/// # Errors
///
/// [`DbError`] when the index cannot be read.
pub fn scan(index: &Index) -> Result<Tally, DbError> {
    let provenance = Provenance::from_meta(&index.stats()?.meta);
    let mut tally = Tally::new(provenance);
    let mut kinds = KindCache::default();
    let skipped = index.walk_dispatchable::<DbError>(&mut |detail: &MemberDetail| {
        let named = kinds.named(index, detail)?;
        tally.add(detail, verdict(detail, &named));
        Ok::<(), DbError>(())
    })?;
    tally.skipped = skipped;
    Ok(tally)
}
