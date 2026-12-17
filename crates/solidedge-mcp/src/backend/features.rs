// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_features`: the feature list of a part or sheet metal document in
//! tree order, with each feature's name, type number and the flags the type libraries offer
//! on features (status, suppression, modeling mode).
//!
//! # Which collection
//!
//! The document's `DesignEdgebarFeatures`, declared on part, sheet metal and weldment
//! documents as a read-only property returning the edge bar's feature collection, described
//! by the type libraries as the ordered features, updated with history changes: taken here as
//! the feature tree in its order (not yet compared with a real edge bar). The per-model
//! `Models` -> `Model.Features` path is not used: it is one model's collection of every
//! feature, described without an order. The
//! description names ordered features only, so synchronous part and sheet metal documents are
//! not read (refused as the wrong kind) until a real session shows what the list holds there;
//! a part's synchronous features, when it lists them, carry their own modeling mode.

use super::DocumentKind;
use super::properties::Text;

/// `Status` numbers of the type libraries' feature-status enumeration.
const STATUS_OK: i64 = 1_216_476_310;
/// Failed.
const STATUS_FAILED: i64 = 1_216_476_311;
/// Warned.
const STATUS_WARNED: i64 = 1_216_476_312;
/// Suppressed.
const STATUS_SUPPRESSED: i64 = 1_216_476_313;
/// Rolled back.
const STATUS_ROLLED_BACK: i64 = 1_216_476_314;

/// A feature's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureStatus {
    /// Computed without trouble.
    Ok,
    /// Failed to compute.
    Failed,
    /// Computed with a warning.
    Warned,
    /// Suppressed.
    Suppressed,
    /// After the rollback marker.
    RolledBack,
    /// Another number.
    Other(i64),
}

impl FeatureStatus {
    /// The status of a `Status` number.
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            STATUS_OK => Self::Ok,
            STATUS_FAILED => Self::Failed,
            STATUS_WARNED => Self::Warned,
            STATUS_SUPPRESSED => Self::Suppressed,
            STATUS_ROLLED_BACK => Self::RolledBack,
            other => Self::Other(other),
        }
    }
}

/// How a feature was modeled (the type libraries' modeling-mode enumeration).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelingMode {
    /// 1.
    Synchronous,
    /// 2: ordered (history-based).
    Ordered,
    /// Another number.
    Other(i64),
}

impl ModelingMode {
    /// The mode of a `ModelingModeType` number.
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            1 => Self::Synchronous,
            2 => Self::Ordered,
            other => Self::Other(other),
        }
    }
}

/// One entry of the feature list. `None` fields are unknown: not answered (sketches and
/// reference planes, for one, offer no status).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureInfo {
    /// Its 0-based position in the list.
    pub position: usize,
    /// Whether Solid Edge returned it at all; when not, every other field is `None`.
    pub read: bool,
    /// Its `Name`.
    pub name: Option<Text>,
    /// Its `Type` number ([`super::selection::type_word`]).
    pub type_number: Option<i64>,
    /// Its `Status`.
    pub status: Option<FeatureStatus>,
    /// Its `Suppress` flag.
    pub suppressed: Option<bool>,
    /// Its `ModelingModeType`.
    pub mode: Option<ModelingMode>,
}

/// A window of a document's feature list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureList {
    /// How many entries the list has.
    pub total: usize,
    /// The 0-based position of `items[0]`.
    pub offset: usize,
    /// The entries read, one per position of the window, so `offset + i` is the position of
    /// `items[i]`; one Solid Edge did not return keeps its place with `read` false.
    pub items: Vec<FeatureInfo>,
    /// How many of `items` could not be read at all.
    pub unreadable: usize,
}

/// The kinds of document whose feature list `se_features` reads.
pub const FEATURE_KINDS: [DocumentKind; 2] = [DocumentKind::Part, DocumentKind::SheetMetal];

/// Whether `se_features` reads documents of `kind`: one of [`FEATURE_KINDS`]. A kind Solid
/// Edge did not answer is tried (as the other one-document tools do).
#[must_use]
pub fn reads_features(kind: Option<DocumentKind>) -> bool {
    kind.is_none_or(|k| FEATURE_KINDS.contains(&k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_and_modes_from_numbers() {
        assert_eq!(FeatureStatus::from_raw(1_216_476_310), FeatureStatus::Ok);
        assert_eq!(FeatureStatus::from_raw(1_216_476_311), FeatureStatus::Failed);
        assert_eq!(FeatureStatus::from_raw(1_216_476_312), FeatureStatus::Warned);
        assert_eq!(FeatureStatus::from_raw(1_216_476_313), FeatureStatus::Suppressed);
        assert_eq!(FeatureStatus::from_raw(1_216_476_314), FeatureStatus::RolledBack);
        assert_eq!(FeatureStatus::from_raw(3), FeatureStatus::Other(3));
        assert_eq!(ModelingMode::from_raw(1), ModelingMode::Synchronous);
        assert_eq!(ModelingMode::from_raw(2), ModelingMode::Ordered);
        assert_eq!(ModelingMode::from_raw(0), ModelingMode::Other(0));
    }

    #[test]
    fn parts_and_sheet_metal_only() {
        assert!(reads_features(Some(DocumentKind::Part)));
        assert!(reads_features(Some(DocumentKind::SheetMetal)));
        assert!(reads_features(None));
        for kind in [
            DocumentKind::Assembly,
            DocumentKind::Draft,
            DocumentKind::Weldment,
            DocumentKind::SynchronousPart,
            DocumentKind::SynchronousSheetMetal,
            DocumentKind::PartViewer,
        ] {
            assert!(!reads_features(Some(kind)), "{kind:?}");
        }
    }
}
