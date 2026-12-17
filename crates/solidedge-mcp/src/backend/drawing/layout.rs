// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the four views of `se_drawing` go, and at what scale. Pure: no Solid Edge.
//!
//! The views are first added at a trial scale and measured ([`ViewBox::from_crops`]): each
//! frame reaches [`VIEW_MARGIN_M`] beyond the drawn geometry, so the margin is taken off and
//! what is left is divided by the trial scale, giving each view's size at scale 1 and where its
//! geometry's centre lies from the view's origin.
//!
//! [`plan`] then tries the standard scales from the largest down. At a scale, the front view
//! goes at the lower left, the top view above it and the right view to its right (third
//! angle), with a gap below and to the right of each view for its dimensions, which Solid Edge
//! places there. The three views fit when they stay inside the sheet's border and clear of the
//! title block at the lower right and the revision table at the upper right. They are tried low
//! (left of the title block) and raised (above it), each with some room from the border first.
//! The isometric view goes in the space above the right view and right of the top view, at the
//! same scale or the largest smaller one that fits there.

/// How far a view's frame reaches beyond its geometry on each side (measured on Solid Edge
/// 2026).
pub const VIEW_MARGIN_M: f64 = 0.00635;
/// The space kept free inside the sheet's edge, for the border.
pub const BORDER_M: f64 = 0.02;
/// The title block at the lower right: width and height (about 0.145 x 0.06 on ANSI B).
pub const TITLE_BLOCK_M: (f64, f64) = (0.15, 0.065);
/// The revision table at the upper right (about 0.13 x 0.02 on ANSI B).
pub const REVISION_TABLE_M: (f64, f64) = (0.135, 0.025);
/// The gap below and to the right of each view with dimensions (they stand up to about
/// 0.035 m outside the view).
pub const GAP_WITH_DIMENSIONS_M: f64 = 0.035;
/// The gap between views without dimensions.
pub const GAP_PLAIN_M: f64 = 0.015;
/// The space kept between the right view and the isometric view above it.
pub const ISO_CLEARANCE_M: f64 = 0.01;
/// A frame this much larger than the empty frame (metres, at scale 1) holds geometry.
pub const GEOMETRY_TOLERANCE_M: f64 = 1e-6;
/// The room from the border tried first, in steps of [`ROOM_STEP_M`] down to none.
const ROOM_STEPS: u32 = 4;
/// See [`ROOM_STEPS`].
const ROOM_STEP_M: f64 = 0.01;

/// The distances from a view's origin to its frame, as `CropLeft`, `CropRight`, `CropTop` and
/// `CropBottom` answer them (metres on the sheet).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Crops {
    /// To the left edge.
    pub left: f64,
    /// To the right edge.
    pub right: f64,
    /// To the top edge.
    pub top: f64,
    /// To the bottom edge.
    pub bottom: f64,
}

/// A view's geometry at scale 1, in model metres.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewBox {
    /// Its width.
    pub width: f64,
    /// Its height.
    pub height: f64,
    /// Where its centre lies right of the view's origin.
    pub dx: f64,
    /// Where its centre lies above the view's origin.
    pub dy: f64,
}

impl ViewBox {
    /// The geometry of a view whose frame was measured as `crops` at `scale`.
    #[must_use]
    pub fn from_crops(crops: Crops, scale: f64) -> Self {
        let margins = 2.0 * VIEW_MARGIN_M;
        let size = |a: f64, b: f64| (a + b - margins).max(0.0) / scale;
        Self {
            width: size(crops.left, crops.right),
            height: size(crops.top, crops.bottom),
            dx: (crops.right - crops.left) / 2.0 / scale,
            dy: (crops.top - crops.bottom) / 2.0 / scale,
        }
    }

    /// Whether the view shows any geometry.
    #[must_use]
    pub fn has_geometry(&self) -> bool {
        self.width > GEOMETRY_TOLERANCE_M || self.height > GEOMETRY_TOLERANCE_M
    }

    /// The origin that puts the geometry's centre at `(x, y)` at `scale`.
    fn origin(&self, (x, y): (f64, f64), scale: f64) -> (f64, f64) {
        (x - self.dx * scale, y - self.dy * scale)
    }
}

/// The four views at scale 1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Extents {
    /// The front view.
    pub front: ViewBox,
    /// The top view.
    pub top: ViewBox,
    /// The right view.
    pub right: ViewBox,
    /// The isometric view.
    pub iso: ViewBox,
}

/// The sheet and what on it is not free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// The sheet's width, metres.
    pub width: f64,
    /// The sheet's height, metres.
    pub height: f64,
}

impl Room {
    /// The usable rectangle inside the border.
    fn inside(&self) -> Rect {
        Rect {
            left: BORDER_M,
            bottom: BORDER_M,
            right: self.width - BORDER_M,
            top: self.height - BORDER_M,
        }
    }

    /// The title block and the revision table.
    fn obstacles(&self) -> [Rect; 2] {
        let inside = self.inside();
        let title = Rect {
            left: inside.right - TITLE_BLOCK_M.0,
            bottom: inside.bottom,
            right: inside.right,
            top: inside.bottom + TITLE_BLOCK_M.1,
        };
        let revision = Rect {
            left: inside.right - REVISION_TABLE_M.0,
            bottom: inside.top - REVISION_TABLE_M.1,
            right: inside.right,
            top: inside.top,
        };
        [title, revision]
    }
}

/// What the caller asks of the layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request<'a> {
    /// The standard scales, smallest first.
    pub scales: &'a [f64],
    /// The scale asked for, if any.
    pub scale: Option<f64>,
    /// Whether dimensions will be retrieved (wider gaps).
    pub dimensions: bool,
}

/// The scales and the views' origins (metres on the sheet).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The scale of the front, top and right views.
    pub scale: f64,
    /// Whether the three views fit at it.
    pub fits: bool,
    /// The largest standard scale at which they fit, `None` when none does.
    pub best: Option<f64>,
    /// The scale of the isometric view.
    pub iso_scale: f64,
    /// Whether the isometric view fits in its space.
    pub iso_fits: bool,
    /// The front view's origin.
    pub front: (f64, f64),
    /// The top view's origin.
    pub top: (f64, f64),
    /// The right view's origin.
    pub right: (f64, f64),
    /// The isometric view's origin.
    pub iso: (f64, f64),
}

/// A rectangle on the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rect {
    left: f64,
    bottom: f64,
    right: f64,
    top: f64,
}

impl Rect {
    fn within(&self, outer: &Self) -> bool {
        self.left >= outer.left
            && self.bottom >= outer.bottom
            && self.right <= outer.right
            && self.top <= outer.top
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.bottom < other.top
            && other.bottom < self.top
    }
}

/// The three flat views' centres at one scale, with what they cover.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Block {
    front: (f64, f64),
    top: (f64, f64),
    right: (f64, f64),
    /// The covered rectangles, each with its dimension gap below and to the right.
    covers: [Rect; 3],
    /// The right edge of the front and top views' column and the top of the bottom row.
    column_right: f64,
    row_top: f64,
}

/// The block with its lower left corner at `corner`.
fn block(extents: &Extents, scale: f64, (corner, gap): ((f64, f64), f64)) -> Block {
    let (f, t, r) = (extents.front, extents.top, extents.right);
    let column = f.width.max(t.width) * scale;
    let row = f.height.max(r.height) * scale;
    let (left, bottom) = (corner.0, corner.1 + gap);
    let front = (left + column / 2.0, bottom + row / 2.0);
    let top = (front.0, bottom + row + gap + t.height * scale / 2.0);
    let right = (left + column + gap + r.width * scale / 2.0, front.1);
    let cover = |(x, y): (f64, f64), v: ViewBox| {
        let (half_w, half_h) = (v.width * scale / 2.0, v.height * scale / 2.0);
        Rect {
            left: x - half_w,
            bottom: y - half_h - gap,
            right: x + half_w + gap,
            top: y + half_h,
        }
    };
    let covers = [cover(front, f), cover(top, t), cover(right, r)];
    Block { front, top, right, covers, column_right: left + column, row_top: bottom + row }
}

/// Whether the block stays inside the border and clear of the title block and revision table.
fn fits(room: &Room, block: &Block) -> bool {
    let inside = room.inside();
    let obstacles = room.obstacles();
    block.covers.iter().all(|c| c.within(&inside) && !obstacles.iter().any(|o| c.overlaps(o)))
}

/// The corners tried, best first: low then raised, each with the most room first.
fn corners() -> impl Iterator<Item = (f64, f64)> {
    [BORDER_M, BORDER_M + TITLE_BLOCK_M.1].into_iter().flat_map(|bottom| {
        (0..=ROOM_STEPS).rev().map(move |step| {
            let room = f64::from(step) * ROOM_STEP_M;
            (BORDER_M + room, bottom + room)
        })
    })
}

/// The first block that fits at `scale`.
fn fitting(room: &Room, extents: &Extents, (scale, gap): (f64, f64)) -> Option<Block> {
    corners().map(|c| block(extents, scale, (c, gap))).find(|b| fits(room, b))
}

/// The scale and origins of the four views. See the module notes.
#[must_use]
pub fn plan(room: &Room, extents: &Extents, request: &Request<'_>) -> Placement {
    let gap = if request.dimensions { GAP_WITH_DIMENSIONS_M } else { GAP_PLAIN_M };
    let largest_first = || request.scales.iter().rev().copied();
    let best = largest_first().find(|s| fitting(room, extents, (*s, gap)).is_some());
    let smallest = request.scales.first().copied().unwrap_or(1.0);
    let scale = request.scale.or(best).unwrap_or(smallest);
    let found = fitting(room, extents, (scale, gap));
    let fits = found.is_some();
    let chosen = found.unwrap_or_else(|| block(extents, scale, ((BORDER_M, BORDER_M), gap)));
    let space = iso_space(room, &chosen, gap);
    let (iso_scale, iso_fits) = iso_fit(extents.iso, &space, (request.scales, scale));
    let centre = ((space.left + space.right) / 2.0, (space.bottom + space.top) / 2.0);
    let (f, t, r) = (extents.front, extents.top, extents.right);
    Placement {
        scale,
        fits,
        best,
        iso_scale,
        iso_fits,
        front: f.origin(chosen.front, scale),
        top: t.origin(chosen.top, scale),
        right: r.origin(chosen.right, scale),
        iso: extents.iso.origin(centre, iso_scale),
    }
}

/// The space of the isometric view: above the right view, right of the top view's
/// dimensions, clear of the title block and the revision table.
fn iso_space(room: &Room, chosen: &Block, gap: f64) -> Rect {
    let inside = room.inside();
    Rect {
        left: chosen.column_right + gap,
        bottom: (chosen.row_top + ISO_CLEARANCE_M).max(inside.bottom + TITLE_BLOCK_M.1 + gap),
        right: inside.right,
        top: inside.top - REVISION_TABLE_M.1,
    }
}

/// The isometric view's scale, `scale` or the largest smaller standard one that fits in
/// `space`, and whether one did (else the smallest).
fn iso_fit(iso: ViewBox, space: &Rect, (scales, scale): (&[f64], f64)) -> (f64, bool) {
    let room_for = |s: f64| {
        iso.width * s <= space.right - space.left && iso.height * s <= space.top - space.bottom
    };
    let smaller = scales.iter().rev().copied().filter(|s| *s < scale);
    let mut candidates = std::iter::once(scale).chain(smaller);
    match candidates.find(|s| room_for(*s)) {
        Some(s) => (s, true),
        None => (scales.first().copied().unwrap_or(scale).min(scale), false),
    }
}

#[cfg(test)]
mod tests;
