// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tapped hole's thread: what the caller asks (a hole database, a thread size, the thread's
//! depth and hand), what Solid Edge reads back, and the checks that need no Solid Edge.
//!
//! Measured on Solid Edge 2026: tapped is a treatment of a regular hole, not a hole type. The
//! size is looked up in the hole database the standard names, and Solid Edge raises no error
//! for a standard or a size it does not have: an unknown standard leaves the thread's
//! description empty and its nominal diameter zero, and an unknown size falls back to the first
//! row of the thread table, a different thread. So the description read back must be the size
//! asked for ([`ThreadRead::check`]). Solid Edge has no call that lists the sizes.
//!
//! A thread is cosmetic unless it is asked to be modelled ([`Thread::physical`]). Measured on
//! Solid Edge 2026: the hole data's `Fit` must be [`FIT_EXACT`] before the size is put, as on a
//! hole made by hand, and with it a cosmetic hole cuts the same volume as without. A modelled
//! thread needs a pitch in the size's row of the hole database; without one Solid Edge gives a
//! cosmetic thread and raises no error, so the hole feature is read back.
//!
//! A pipe size is taken as any other; what differs for it is in [`super::pipe`].

use super::pipe::{PipeRead, ThreadFamily};
use super::{HoleExtent, check_size, in_units};
use crate::backend::modeling::{TOLERANCE_M, Units};
use crate::live::safe_text;

/// The longest standard or size taken, in characters.
pub const MAX_THREAD_TEXT: usize = 64;
/// The diameter `HoleDataCollection.Add` gets for a tapped hole, in metres: the thread size
/// put afterwards replaces it, and the hole is cut at the thread's minor diameter.
pub const TAPPED_ADD_DIAMETER_M: f64 = 0.001;
/// `HoleData.TreatmentType` of a tapped hole.
pub const TREATMENT_TAPPED: i64 = 37;
/// `HoleData.SubType` of a hole whose thread comes from the standard's thread table.
pub const SUBTYPE_STANDARD_THREAD: &str = "Standard Thread";
/// `HoleData.Fit` of every tapped hole, put before the size: what a hole made by hand has, and
/// what a modelled thread needs.
pub const FIT_EXACT: &str = "Exact";
/// `HoleData.ThreadDepthMethod`: the thread runs the full depth of the hole.
pub const THREAD_DEPTH_FULL: i64 = 44;
/// `HoleData.ThreadDepthMethod`: the thread is `ThreadDepth` deep.
pub const THREAD_DEPTH_FINITE: i64 = 13;
/// `HoleData.ThreadDepthMethod`: the thread runs through all.
pub const THREAD_DEPTH_THROUGH_ALL: i64 = 16;
/// Why a modelled thread is refused between two planes: `Holes.AddFromToEx` was not measured.
const MODELLED_BETWEEN: &str = "A modelled thread is not offered between two planes yet; give a \
    `depth`, `through_all: true` or `through_next: true`, or leave out `physical_thread`.";

/// How deep the thread goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ThreadDepth {
    /// The full depth of the hole.
    Full,
    /// A depth from the plane, in metres.
    Finite(f64),
}

/// The thread of a tapped hole, as asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    /// The hole database's name, trimmed.
    pub standard: String,
    /// The thread size as the hole database names it, trimmed (e.g. `M6`).
    pub size: String,
    /// How deep the thread goes.
    pub depth: ThreadDepth,
    /// A left-hand thread.
    pub left_handed: bool,
    /// The thread modelled in the solid (a physical thread) instead of a cosmetic one.
    pub physical: bool,
}

impl Thread {
    /// The `ThreadDepthMethod` number for a hole of `extent`: a finite thread, else the full
    /// depth of a hole with a depth, or through all for a through-all, through-next or from/to
    /// hole (from/to as through next; not measured).
    #[must_use]
    pub fn depth_method(&self, extent: HoleExtent) -> i64 {
        match (self.depth, extent) {
            (ThreadDepth::Finite(_), _) => THREAD_DEPTH_FINITE,
            (ThreadDepth::Full, HoleExtent::Finite { .. }) => THREAD_DEPTH_FULL,
            (
                ThreadDepth::Full,
                HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. },
            ) => THREAD_DEPTH_THROUGH_ALL,
        }
    }

    /// `left` or `right`.
    #[must_use]
    pub fn hand(&self) -> &'static str {
        if self.left_handed { "left" } else { "right" }
    }

    /// `thread`, or `modelled thread` for a physical one.
    #[must_use]
    pub fn noun(&self) -> &'static str {
        if self.physical { "modelled thread" } else { "thread" }
    }

    /// The thread's depth in words, in `units`.
    #[must_use]
    pub fn depth_words(&self, units: Units) -> String {
        match self.depth {
            ThreadDepth::Full => "the full depth of the hole".to_owned(),
            ThreadDepth::Finite(depth) => in_units(depth, units),
        }
    }

    /// The standard and the size must be short plain texts, a modelled thread is not taken
    /// between two planes, and a thread depth must fit a hole of `extent`; `units` is only for
    /// the error text.
    pub(super) fn check(&self, extent: HoleExtent, units: Units) -> Result<(), String> {
        check_text(&self.standard, "standard")?;
        check_text(&self.size, "size")?;
        if self.physical && matches!(extent, HoleExtent::FromTo { .. }) {
            return Err(MODELLED_BETWEEN.to_owned());
        }
        let ThreadDepth::Finite(depth) = self.depth else {
            return Ok(());
        };
        check_size(depth, "thread_depth", units)?;
        match extent {
            HoleExtent::Finite { depth: hole, .. } if depth > hole + TOLERANCE_M => Err(format!(
                "`thread_depth` is {}, deeper than the hole's `depth` ({}); give at most the \
                 hole's depth, or leave it out to thread the full depth.",
                in_units(depth, units),
                in_units(hole, units)
            )),
            _ => Ok(()),
        }
    }
}

/// A standard or size: not empty, at most [`MAX_THREAD_TEXT`] characters, no control
/// characters.
fn check_text(text: &str, what: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(format!("`{what}` is empty; a tapped hole needs its `standard` and `size`."));
    }
    let count = text.chars().count();
    if count > MAX_THREAD_TEXT {
        return Err(format!(
            "`{what}` is {count} characters long; give at most {MAX_THREAD_TEXT}."
        ));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("`{what}` holds a control character; give plain text."));
    }
    Ok(())
}

/// What a tapped hole's data reads back once its thread is set; lengths in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadRead {
    /// `ThreadDescription`; empty when it was not answered.
    pub description: String,
    /// `ThreadNominalDiameter`.
    pub nominal: Option<f64>,
    /// `ThreadTapDrillDiameter`.
    pub tap_drill: Option<f64>,
    /// `ThreadMinorDiameter`: the diameter a cosmetic thread's hole is cut at.
    pub minor: Option<f64>,
    /// The thread is modelled: it was asked to be, and the hole feature's
    /// `CreatePhysicalThread` read true (a hole whose thread was not modelled is deleted
    /// again). False for a cosmetic thread, whose feature is not asked.
    pub physical: bool,
    /// The family the size belongs to, from `ThreadSetting`; `None` when it was not answered
    /// or is none of the three, and the thread is then treated as a standard one.
    pub family: Option<ThreadFamily>,
    /// The table data of a pipe size; `None` for a standard thread.
    pub pipe: Option<PipeRead>,
}

impl ThreadRead {
    /// The nominal diameter, when the hole database gave the thread that was asked: the
    /// description must be the size asked for (compared trimmed, exactly) and the nominal
    /// diameter above zero.
    ///
    /// # Errors
    ///
    /// A sentence that names what was asked and what Solid Edge made of it.
    pub fn check(&self, thread: &Thread) -> Result<f64, String> {
        let standard = safe_text(&thread.standard, MAX_THREAD_TEXT);
        let size = safe_text(&thread.size, MAX_THREAD_TEXT);
        let found = self.description.trim();
        if found.is_empty() {
            return Err(format!(
                "the standard \"{standard}\" is not one of the hole databases installed with \
                 Solid Edge (the thread read back has no description); give the name of an \
                 installed hole database, as Solid Edge's hole dialog lists it"
            ));
        }
        if found != thread.size.trim() {
            return Err(format!(
                "Solid Edge does not offer the size \"{size}\" in the standard \"{standard}\" (it \
                 fell back to \"{}\"); give a size exactly as that hole database names it",
                safe_text(found, MAX_THREAD_TEXT)
            ));
        }
        match self.nominal {
            Some(nominal) if nominal.is_finite() && nominal > 0.0 => Ok(nominal),
            _ => Err(format!(
                "the thread \"{size}\" of the standard \"{standard}\" read back no nominal \
                 diameter"
            )),
        }
    }
}
