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
//! title block at the lower right and the revision table at the upper right. Several places are
//! tried at each scale: near the middle of the free space first, then closer to the edges, then
//! raised above the title block.
//! The isometric view goes in the space above the right view and right of the top view, at the
//! same scale or the largest smaller one that fits there.

/// How far a view's frame reaches beyond its geometry on each side (measured on Solid Edge
/// 2026).
pub const VIEW_MARGIN_M: f64 = 0.00635;
/// The space kept free inside the sheet's edge, for the border.
pub const BORDER_M: f64 = 0.02;
/// The title block at the lower right: what it takes of the sheet's width and height, from the
/// sheet's corner (measured on ANSI A 0.149 x 0.061 and ANSI B 0.159 x 0.061).
pub const TITLE_BLOCK_M: (f64, f64) = (0.16, 0.063);
/// The revision table at the upper right, from the sheet's corner (measured on ANSI A
/// 0.134 x 0.029 and ANSI B 0.143 x 0.029).
pub const REVISION_TABLE_M: (f64, f64) = (0.145, 0.03);
/// The gap below and to the right of each view with dimensions (they stand up to about
/// 0.035 m outside the view).
pub const GAP_WITH_DIMENSIONS_M: f64 = 0.035;
/// The room left of the front and top views with dimensions: some stand there too.
pub const LEFT_GAP_WITH_DIMENSIONS_M: f64 = 0.025;
/// The gap between views without dimensions.
pub const GAP_PLAIN_M: f64 = 0.015;
/// The space kept between the right view and the isometric view above it.
pub const ISO_CLEARANCE_M: f64 = 0.01;
/// A frame this much larger than the empty frame (metres, at scale 1) holds geometry.
pub const GEOMETRY_TOLERANCE_M: f64 = 1e-6;
/// How far past the border a view placed exactly on it may come out by rounding.
const ROUNDING_M: f64 = 1e-9;
/// The shares of the free width left of the views that are tried, best first.
const SHARES_X: [f64; 4] = [0.35, 0.2, 0.1, 0.0];
/// The shares of the free height below the views that are tried, best first.
const SHARES_Y: [f64; 5] = [0.5, 0.35, 0.2, 0.1, 0.0];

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
        let title = Rect {
            left: self.width - TITLE_BLOCK_M.0,
            bottom: 0.0,
            right: self.width,
            top: TITLE_BLOCK_M.1,
        };
        let revision = Rect {
            left: self.width - REVISION_TABLE_M.0,
            bottom: self.height - REVISION_TABLE_M.1,
            right: self.width,
            top: self.height,
        };
        [title, revision]
    }
}

/// The space kept around each view for its dimensions.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Gaps {
    /// Below and to the right.
    after: f64,
    /// To the left of the front and top views.
    left: f64,
}

impl Gaps {
    fn new(dimensions: bool) -> Self {
        if dimensions {
            Self { after: GAP_WITH_DIMENSIONS_M, left: LEFT_GAP_WITH_DIMENSIONS_M }
        } else {
            Self { after: GAP_PLAIN_M, left: 0.0 }
        }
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
    /// Whether it lies in `outer`, its edges included (up to [`ROUNDING_M`]).
    fn within(&self, outer: &Self) -> bool {
        self.left >= outer.left - ROUNDING_M
            && self.bottom >= outer.bottom - ROUNDING_M
            && self.right <= outer.right + ROUNDING_M
            && self.top <= outer.top + ROUNDING_M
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
    /// The covered rectangles, each with its room for dimensions.
    covers: [Rect; 3],
    /// The right edge of the front and top views' column and the top of the bottom row.
    column_right: f64,
    row_top: f64,
}

/// The block with its lower left corner at `corner`.
fn block(extents: &Extents, scale: f64, (corner, gaps): ((f64, f64), Gaps)) -> Block {
    let gap = gaps.after;
    let (f, t, r) = (extents.front, extents.top, extents.right);
    let column = f.width.max(t.width) * scale;
    let row = f.height.max(r.height) * scale;
    let (left, bottom) = (corner.0 + gaps.left, corner.1 + gap);
    let front = (left + column / 2.0, bottom + row / 2.0);
    let top = (front.0, bottom + row + gap + t.height * scale / 2.0);
    let right = (left + column + gap + r.width * scale / 2.0, front.1);
    let cover = |(x, y): (f64, f64), v: ViewBox, before: f64| {
        let (half_w, half_h) = (v.width * scale / 2.0, v.height * scale / 2.0);
        Rect {
            left: x - half_w - before,
            bottom: y - half_h - gap,
            right: x + half_w + gap,
            top: y + half_h,
        }
    };
    let covers = [cover(front, f, gaps.left), cover(top, t, gaps.left), cover(right, r, 0.0)];
    Block { front, top, right, covers, column_right: left + column, row_top: bottom + row }
}

/// Whether the block stays inside the border and clear of the title block and revision table.
fn fits(room: &Room, block: &Block) -> bool {
    let inside = room.inside();
    let obstacles = room.obstacles();
    block.covers.iter().all(|c| c.within(&inside) && !obstacles.iter().any(|o| c.overlaps(o)))
}

/// The lower left corners tried for the block, best first: shares of the free space (the
/// isometric view's width is not free), each also raised above the title block.
fn corners(room: &Room, extents: &Extents, (scale, gaps): (f64, Gaps)) -> Vec<(f64, f64)> {
    let inside = room.inside();
    let at_zero = block(extents, scale, ((0.0, 0.0), gaps));
    let reach = |edge: fn(&Rect) -> f64| at_zero.covers.iter().map(edge).fold(0.0, f64::max);
    let width = reach(|c| c.right) + extents.iso.width * scale;
    let free_x = (inside.right - inside.left - width).max(0.0);
    let free_y = (inside.top - inside.bottom - reach(|c| c.top)).max(0.0);
    let low = SHARES_Y.iter().map(|share| inside.bottom + free_y * share);
    low.chain([TITLE_BLOCK_M.1])
        .flat_map(|y| SHARES_X.iter().map(move |share| (inside.left + free_x * share, y)))
        .collect()
}

/// The first block that fits at `scale`.
fn fitting(room: &Room, extents: &Extents, (scale, gaps): (f64, Gaps)) -> Option<Block> {
    corners(room, extents, (scale, gaps))
        .into_iter()
        .map(|c| block(extents, scale, (c, gaps)))
        .find(|b| fits(room, b))
}

/// The scale and origins of the four views. See the module notes.
#[must_use]
pub fn plan(room: &Room, extents: &Extents, request: &Request<'_>) -> Placement {
    let gaps = Gaps::new(request.dimensions);
    let largest_first = || request.scales.iter().rev().copied();
    let best = largest_first().find(|s| fitting(room, extents, (*s, gaps)).is_some());
    let smallest = request.scales.first().copied().unwrap_or(1.0);
    let scale = request.scale.or(best).unwrap_or(smallest);
    let found = fitting(room, extents, (scale, gaps));
    let fits = found.is_some();
    let chosen = found.unwrap_or_else(|| block(extents, scale, ((BORDER_M, BORDER_M), gaps)));
    let space = iso_space(room, &chosen, gaps.after);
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
        bottom: chosen.row_top.max(TITLE_BLOCK_M.1) + ISO_CLEARANCE_M,
        right: inside.right,
        top: room.height - REVISION_TABLE_M.1 - ISO_CLEARANCE_M,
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
