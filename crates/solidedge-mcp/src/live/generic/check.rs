// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Checker`]: what `se_get` and `se_call` run on the target's live type identity before
//! anything is sent: the member's entry in the API index (looked up by type name **and**
//! library), the kinds of the named types its parameters use, the signature check
//! ([`signature`]) and the permission mode ([`policy`]). `se_set` runs the same lookup, then its
//! own check ([`set::check`]) and deny rule ([`policy::check_set`]).

use se_index::db::{DbError, Index, MemberDetail, TypeInfo, TypeKind};

use crate::backend::generic::refusal::MemberRef;
use crate::backend::generic::set::{self, SetCall};
use crate::backend::generic::signature::{
    self, MAX_ALIAS_DEPTH, NamedKind, NamedKinds, SignatureCall,
};
use crate::backend::generic::{
    CallKind, CallPlan, GenericArg, GenericRefusal, GenericRequest, ObjectType, SetPlan,
    SetRequest, policy,
};
use crate::mode::Mode;

/// The index failure as a refusal.
fn failed(error: &DbError) -> GenericRefusal {
    GenericRefusal::IndexFailed { cause: error.to_string() }
}

/// What a named type is, given every type of that name the index holds (across libraries):
/// one kind, or [`NamedKind::Other`]. Also used by the coverage report.
pub(crate) fn kind_of_types(types: &[TypeInfo]) -> NamedKind {
    let mut kinds = types.iter().map(|t| match t.kind {
        TypeKind::Enum => NamedKind::Enum,
        TypeKind::Interface | TypeKind::Dispinterface | TypeKind::Coclass => NamedKind::Interface,
        TypeKind::Alias => t.alias_target.clone().map_or(NamedKind::Other, NamedKind::Alias),
        _ => NamedKind::Other,
    });
    let Some(first) = kinds.next() else {
        return NamedKind::Other;
    };
    if kinds.all(|k| k == first) { first } else { NamedKind::Other }
}

/// What a named type is, as the index says.
fn kind_of(index: &Index, name: &str) -> Result<NamedKind, GenericRefusal> {
    let types = index.type_by_name(name, None).map_err(|e| failed(&e))?;
    Ok(kind_of_types(&types))
}

/// The kinds of `names` and of the types their aliases name, up to [`MAX_ALIAS_DEPTH`] levels;
/// `lookup` answers one name. Also used by the coverage report.
pub(crate) fn resolve_named<E>(
    names: Vec<String>,
    lookup: &mut dyn FnMut(&str) -> Result<NamedKind, E>,
) -> Result<NamedKinds, E> {
    let mut kinds = NamedKinds::default();
    let mut level = names;
    for _ in 0..=MAX_ALIAS_DEPTH {
        let mut next = Vec::new();
        for name in level {
            let kind = lookup(&name)?;
            if let NamedKind::Alias(target) = &kind {
                next.extend(signature::named_type(target));
            }
            kinds.insert(&name, kind);
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    Ok(kinds)
}

/// The kinds of `names`, read from `index`.
fn named_kinds(index: &Index, names: Vec<String>) -> Result<NamedKinds, GenericRefusal> {
    resolve_named(names, &mut |name| kind_of(index, name))
}

/// The check of one generic call; it owns the index it reads.
pub struct Checker {
    index: Index,
    mode: Mode,
    kind: CallKind,
    member: String,
    args: Vec<GenericArg>,
}

impl Checker {
    /// The check of `request` in `mode`, reading `index`.
    #[must_use]
    pub fn new(index: Index, mode: Mode, request: &GenericRequest) -> Self {
        Self {
            index,
            mode,
            kind: request.kind,
            member: request.member.clone(),
            args: request.args.clone(),
        }
    }

    /// The check of the `se_set` `request` in `mode`, reading `index`.
    #[must_use]
    pub fn for_set(index: Index, mode: Mode, request: &SetRequest) -> Self {
        Self {
            index,
            mode,
            kind: CallKind::Set,
            member: request.member.clone(),
            args: vec![request.value.clone()],
        }
    }

    /// The member's entries in the index for `object`, the target's live type identity.
    fn entries(&self, object: &ObjectType) -> Result<Vec<MemberDetail>, GenericRefusal> {
        let found = self.index.member(&object.name, &self.member, Some(&object.library));
        found.map_err(|e| failed(&e))
    }

    /// Checks the member on `object`, the target's live type identity, and answers how to send
    /// its by-reference parameters.
    ///
    /// # Errors
    ///
    /// The first [`GenericRefusal`] found: not in the index, a signature or argument that does
    /// not fit, a method the mode does not allow, or an index that cannot be read.
    pub fn check(&self, object: &ObjectType) -> Result<CallPlan, GenericRefusal> {
        let at = MemberRef { object: object.clone(), member: self.member.clone() };
        let found = self.entries(object)?;
        let detail =
            signature::pick(&found).ok_or_else(|| GenericRefusal::NotInIndex(at.clone()))?;
        let named = named_kinds(&self.index, signature::named_types(detail))?;
        let call = SignatureCall { kind: self.kind, at: &at, args: &self.args, named: &named };
        let plan = signature::check(detail, &call)?;
        policy::check(self.mode, self.kind, &detail.name)?;
        Ok(plan)
    }

    /// Checks the `se_set` request on `object`, the target's live type identity: the property
    /// in the index, the value against its declared type, then the deny rule on the name as the
    /// index resolved it. Answers whether the property can be read back.
    ///
    /// # Errors
    ///
    /// The first [`GenericRefusal`] found, or an index that cannot be read.
    pub fn check_set(&self, object: &ObjectType) -> Result<SetPlan, GenericRefusal> {
        let at = MemberRef { object: object.clone(), member: self.member.clone() };
        let found = self.entries(object)?;
        let detail =
            signature::pick(&found).ok_or_else(|| GenericRefusal::NotInIndex(at.clone()))?;
        let named = named_kinds(&self.index, set::named_types(detail))?;
        // A checker made for `se_set` holds exactly one value; none is a value left out.
        let missing = GenericArg::Missing;
        let value = self.args.first().unwrap_or(&missing);
        let plan = set::check(detail, &SetCall { at: &at, value, named: &named })?;
        policy::check_set(object, &detail.name)?;
        Ok(plan)
    }
}
