// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`ItemsChecker`]: what `se_items` runs on live types before anything is sent to them. It
//! looks members up in the API index by type name **and** library and decides with the generic
//! tools' own signature check ([`signature`]) and permission mode ([`policy`]), never with
//! rules of its own:
//!
//! - a collection has `Count`, a readable property with no parameters, and `Item`, a method or
//!   property that the generic tools would send one integer to, whose first parameter takes an
//!   integer or anything;
//! - a property is read on an item when the generic tools would read it with no arguments
//!   (readable, no required parameter) and its declared result is plain: text, an integer, a
//!   number or a boolean.

use se_index::db::{DbError, Index, MemberDetail, MemberKind};

use crate::backend::generic::items::{
    COUNT_MEMBER, CollectionMembers, ITEM_MEMBER, ItemsCheck, ItemsRefusal, PropertyCheck,
};
use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::signature::{
    self, MAX_ALIAS_DEPTH, NamedKinds, ParamClass, SignatureCall,
};
use crate::backend::generic::{CallKind, GenericArg, GenericRefusal, ObjectType, Scalar, policy};
use crate::live::generic::check::{kind_of_types, resolve_named};
use crate::mode::Mode;

/// The index `Item` is checked with: the first item.
const FIRST_ITEM: i64 = 1;
/// What `Item`'s first parameter may take.
const ITEM_INDEX_CLASSES: [ParamClass; 2] = [ParamClass::Integer, ParamClass::Anything];
/// The declared results of the properties read on items.
const PLAIN_RESULTS: [ParamClass; 4] =
    [ParamClass::Text, ParamClass::Integer, ParamClass::Number, ParamClass::Boolean];

/// A member's index entry with the kinds of the named types it uses.
struct Entry {
    detail: MemberDetail,
    named: NamedKinds,
}

impl Entry {
    /// What the declared type `text` is, as the generic tools classify it.
    fn class(&self, text: Option<&str>) -> Option<ParamClass> {
        text.map(|t| signature::classify(t, &self.named, MAX_ALIAS_DEPTH))
    }
}

/// The index failure as a refusal.
fn failed(error: &DbError) -> ItemsRefusal {
    GenericRefusal::IndexFailed { cause: error.to_string() }.into()
}

/// The checks of one `se_items` call; it owns the index it reads.
pub struct ItemsChecker {
    index: Index,
    mode: Mode,
}

impl ItemsChecker {
    /// The checks in `mode`, reading `index`.
    #[must_use]
    pub fn new(index: Index, mode: Mode) -> Self {
        Self { index, mode }
    }

    /// The entry of `member` on `object` with its named types' kinds; `None` when the index
    /// does not know it.
    fn entry(&self, object: &ObjectType, member: &str) -> Result<Option<Entry>, DbError> {
        let found = self.index.member(&object.name, member, Some(&object.library))?;
        let Some(detail) = signature::pick(&found).cloned() else {
            return Ok(None);
        };
        let mut names = signature::named_types(&detail);
        names.extend(detail.return_type.as_deref().and_then(signature::named_type));
        let named = resolve_named(names, &mut |name| {
            self.index.type_by_name(name, None).map(|types| kind_of_types(&types))
        })?;
        Ok(Some(Entry { detail, named }))
    }

    /// Whether the generic tools would send a `kind` access with `args` to `entry` on
    /// `object`, the permission mode included.
    fn passes(
        &self,
        object: &ObjectType,
        entry: &Entry,
        asked: (CallKind, &[GenericArg]),
    ) -> bool {
        let (kind, args) = asked;
        let at = MemberRef { object: object.clone(), member: entry.detail.name.clone() };
        let call = SignatureCall { kind, at: &at, args, named: &entry.named };
        signature::check(&entry.detail, &call).is_ok()
            && policy::check(self.mode, kind, &entry.detail.name).is_ok()
    }

    /// The name of `object`'s `Count`, when it counts it.
    fn count(&self, object: &ObjectType) -> Result<Option<String>, DbError> {
        let Some(entry) = self.entry(object, COUNT_MEMBER)? else {
            return Ok(None);
        };
        let fits =
            entry.detail.params.is_empty() && self.passes(object, &entry, (CallKind::Get, &[]));
        Ok(fits.then_some(entry.detail.name))
    }

    /// The name of `object`'s `Item` and how it is reached, when it takes an index.
    fn item(&self, object: &ObjectType) -> Result<Option<(String, CallKind)>, DbError> {
        let Some(entry) = self.entry(object, ITEM_MEMBER)? else {
            return Ok(None);
        };
        let kind = match entry.detail.kind {
            MemberKind::Method => CallKind::Call,
            _ => CallKind::Get,
        };
        let first = entry.detail.params.first().and_then(|p| entry.class(p.type_text.as_deref()));
        let takes_index = first.is_some_and(|class| ITEM_INDEX_CLASSES.contains(&class));
        let args = [GenericArg::Scalar(Scalar::Int(FIRST_ITEM))];
        let fits = takes_index && self.passes(object, &entry, (kind, &args));
        Ok(fits.then_some((entry.detail.name, kind)))
    }

    /// The name of the property `name` on `object`, when it is read on items.
    fn readable(&self, object: &ObjectType, name: &str) -> Result<Option<String>, DbError> {
        let Some(entry) = self.entry(object, name)? else {
            return Ok(None);
        };
        let result = entry.class(entry.detail.return_type.as_deref());
        let plain = result.is_some_and(|class| PLAIN_RESULTS.contains(&class));
        let property = matches!(entry.detail.kind, MemberKind::Property);
        let fits = property && plain && self.passes(object, &entry, (CallKind::Get, &[]));
        Ok(fits.then_some(entry.detail.name))
    }
}

impl ItemsCheck for ItemsChecker {
    fn collection(&self, object: &ObjectType) -> Result<CollectionMembers, ItemsRefusal> {
        let count = self.count(object).map_err(|e| failed(&e))?;
        let item = self.item(object).map_err(|e| failed(&e))?;
        match (count, item) {
            (Some(count), Some((item, item_kind))) => {
                Ok(CollectionMembers { count, item, item_kind })
            }
            _ => Err(ItemsRefusal::NotACollection(object.clone())),
        }
    }

    fn property(&self, object: &ObjectType, name: &str) -> PropertyCheck {
        match self.readable(object, name) {
            Ok(Some(name)) => PropertyCheck::Readable(name),
            Ok(None) => PropertyCheck::NotOnType,
            Err(error) => PropertyCheck::IndexFailed(error.to_string()),
        }
    }
}
