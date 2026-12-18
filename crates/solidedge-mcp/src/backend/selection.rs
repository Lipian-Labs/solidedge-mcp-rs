// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_selection` (what is selected in a document) and what `se_features`
//! shares with it: an object's type number in words ([`type_word`]).
//!
//! # Type numbers
//!
//! Solid Edge objects answer `Type` with a number from one of several enumerations of the
//! installed type libraries: the object-type enumeration (sketches, reference planes,
//! occurrences, dimensions, ...) and the feature-type enumeration (protrusions, cutouts,
//! holes, ...). The two share no number. [`type_word`] knows a chosen subset of both, each
//! number checked against the API index built from the installed type libraries and found in
//! no other enumeration there (one object-type number that another enumeration also uses is
//! left out for that reason). Any other number is shown raw: it may come from an enumeration
//! this list does not cover (faces and edges answer with their own), and `se_api_enum` with
//! the number finds its name.

use super::DocumentKind;
use super::properties::Text;

/// Feature-type numbers in words (the feature-type enumeration).
const FEATURE_TYPES: [(i64, &str); 54] = [
    (-2_099_521_208, "bead"),
    (-1_906_466_896, "bend"),
    (-1_489_778_563, "body"),
    (-848_873_917, "boolean"),
    (-615_522_252, "break corner"),
    (462_094_742, "chamfer"),
    (138_029_688, "close corner"),
    (281_089_316, "contour flange"),
    (1_189_339_109, "coordinate system"),
    (-1_871_757_644, "copied part"),
    (2_113_150_981, "delete face"),
    (721_904_086, "dimple"),
    (462_094_746, "draft"),
    (611_936_790, "drawn cutout"),
    (-2_101_998_503, "emboss"),
    (1_786_053_696, "etch"),
    (462_094_714, "extruded cutout"),
    (462_094_706, "extruded protrusion"),
    (499_918_320, "extruded surface"),
    (-1_042_199_833, "feature group"),
    (-1_752_010_637, "flange"),
    (758_717_329, "gusset"),
    (1_197_717_883, "helical cutout"),
    (-1_204_891_230, "helical protrusion"),
    (462_094_722, "hole"),
    (395_285_420, "jog"),
    (-483_645_223, "lip"),
    (2_057_842_149, "lofted cutout"),
    (438_063_868, "lofted flange"),
    (2_057_842_144, "lofted protrusion"),
    (421_475_437, "lofted surface"),
    (316_506_019, "louver"),
    (66_247_736, "mirror copy"),
    (1_908_287_958, "mirror part"),
    (-292_547_215, "normal cutout"),
    (1_587_872_528, "offset surface"),
    (-416_228_998, "pattern"),
    (-504_033_272, "rebend"),
    (462_094_718, "revolved cutout"),
    (462_094_710, "revolved protrusion"),
    (-1_934_200_528, "revolved surface"),
    (462_094_730, "rib"),
    (462_094_738, "round"),
    (1_336_556_513, "slot"),
    (-398_746_894, "swept cutout"),
    (-2_101_194_894, "swept protrusion"),
    (421_475_439, "swept surface"),
    (-1_470_838_992, "tab"),
    (990_795_800, "thicken"),
    (462_094_734, "thin wall"),
    (-1_199_320_480, "tube"),
    (1_323_346_977, "unbend"),
    (-1_468_087_919, "user-defined pattern"),
    (-85_880_079, "vent"),
];

/// Object-type numbers in words (the object-type enumeration).
const OBJECT_TYPES: [(i64, &str); 35] = [
    (-1_654_322_688, "2D arc"),
    (-1_803_336_960, "2D B-spline curve"),
    (-1_876_241_792, "2D circle"),
    (-1_555_480_560, "2D ellipse"),
    (760_091_584, "2D line"),
    (-1_728_529_392, "2D point"),
    (-2_054_330_988, "3D sketch"),
    (1_290_792_304, "angular relationship"),
    (-1_442_041_198, "assembly reference plane"),
    (1_472_929_712, "axial relationship"),
    (384_307_874, "balloon"),
    (505_332_097, "center line"),
    (505_332_096, "center mark"),
    (-1_282_956_375, "coordinate system relationship"),
    (-1_727_514_096, "datum frame"),
    (488_188_096, "dimension"),
    (1_298_446_368, "drawing view"),
    (1_959_028_688, "ground relationship"),
    (-637_360_432, "group"),
    (1_421_415_312, "leader"),
    (1_610_764_741, "occurrence"),
    (-1_879_909_117, "part occurrence"),
    (-2_058_948_880, "planar relationship"),
    (-31_813_184, "point relationship"),
    (1_584_866_912, "profile"),
    (-1_521_484_909, "profile set"),
    (-961_115_504, "reference axis"),
    (732_824_896, "reference plane"),
    (-945_616_692, "sheet view"),
    (1_689_979_564, "sketch"),
    (-1_879_909_116, "subassembly occurrence"),
    (918_452_310, "tangent relationship"),
    (2_004_510_816, "text box"),
    (1_984_425_411, "variable"),
    (-42_581_280, "weld symbol"),
];

/// Geometry-type numbers in words (the geometry-type enumeration, and the object type a
/// selected edge answers with). Measured with a face and an edge of a part selected.
const GEOMETRY_TYPES: [(i64, &str); 5] = [
    (940_686_830, "3D line"),
    (167_551_091, "body geometry"),
    (167_551_093, "edge"),
    (167_551_075, "face"),
    (167_551_101, "vertex"),
];

/// An object's `Type` number in words ("extruded protrusion", "reference plane", ...), `None`
/// for a number this list does not hold (see the module notes).
#[must_use]
pub fn type_word(number: i64) -> Option<&'static str> {
    FEATURE_TYPES
        .iter()
        .chain(OBJECT_TYPES.iter())
        .chain(GEOMETRY_TYPES.iter())
        .find(|(n, _)| *n == number)
        .map(|(_, w)| *w)
}

/// One selected object. `None` fields are unknown: not answered, or (`name`) the object has
/// no name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectedItem {
    /// Its 0-based position in the selection.
    pub position: usize,
    /// Whether Solid Edge returned it at all; when not, every other field is `None`.
    pub read: bool,
    /// Its `Type` number ([`type_word`]).
    pub type_number: Option<i64>,
    /// Its `Name`; many selectable objects (faces, edges) have none.
    pub name: Option<Text>,
}

/// A window of a document's selection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// How many objects are selected.
    pub total: usize,
    /// The 0-based position of `items[0]`.
    pub offset: usize,
    /// The objects read, one per position of the window, so `offset + i` is the position of
    /// `items[i]`; one Solid Edge did not return keeps its place with `read` false.
    pub items: Vec<SelectedItem>,
    /// How many of `items` could not be read at all.
    pub unreadable: usize,
}

/// Whether `se_selection` reads documents of `kind`: every kind but the viewers and the type
/// library's "unknown" type. A kind Solid Edge did not answer is tried.
#[must_use]
pub fn reads_selection(kind: Option<DocumentKind>) -> bool {
    !matches!(
        kind,
        Some(
            DocumentKind::Unspecified
                | DocumentKind::AssemblyViewer
                | DocumentKind::PartViewer
                | DocumentKind::DraftViewer
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_numbers_have_words_from_every_enumeration() {
        assert_eq!(type_word(462_094_706), Some("extruded protrusion"));
        assert_eq!(type_word(-1_752_010_637), Some("flange"));
        assert_eq!(type_word(732_824_896), Some("reference plane"));
        assert_eq!(type_word(1_689_979_564), Some("sketch"));
        assert_eq!(type_word(-1_879_909_117), Some("part occurrence"));
        assert_eq!(type_word(167_551_075), Some("face"));
        assert_eq!(type_word(940_686_830), Some("3D line"));
        // The sub-occurrence number is also a topology type number: left out.
        assert_eq!(type_word(-1_020_639_365), None);
        assert_eq!(type_word(7), None);
    }

    #[test]
    fn the_word_lists_hold_each_number_once() {
        let mut numbers: Vec<i64> = FEATURE_TYPES
            .iter()
            .chain(OBJECT_TYPES.iter())
            .chain(GEOMETRY_TYPES.iter())
            .map(|(n, _)| *n)
            .collect();
        let all = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), all);
    }

    #[test]
    fn viewers_have_no_selection_here() {
        assert!(reads_selection(Some(DocumentKind::Draft)));
        assert!(reads_selection(Some(DocumentKind::SynchronousAssembly)));
        assert!(reads_selection(None));
        assert!(!reads_selection(Some(DocumentKind::DraftViewer)));
        assert!(!reads_selection(Some(DocumentKind::Unspecified)));
    }
}
