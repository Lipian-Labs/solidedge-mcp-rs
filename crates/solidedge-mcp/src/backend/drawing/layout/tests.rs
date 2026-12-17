// SPDX-License-Identifier: MIT OR Apache-2.0
//! The layout of `se_drawing` on invented parts: sizes from the frames, the scale picked, the
//! views aligned and kept clear of the title block, a scale asked for that does not fit, and
//! the isometric view's own scale.

use super::*;
use crate::backend::drawing::{ANSI_SCALES, ISO_SCALES, SheetSize};

/// Metres per inch.
const IN: f64 = 0.0254;

fn room(sheet: SheetSize) -> Room {
    let (width, height) = sheet.nominal();
    Room { width, height }
}

fn view(width: f64, height: f64) -> ViewBox {
    ViewBox { width, height, dx: 0.0, dy: 0.0 }
}

/// A block `x` wide, `y` deep and `z` high (metres), with an isometric view `iso` in size.
fn block_part(x: f64, y: f64, z: f64, iso: (f64, f64)) -> Extents {
    Extents { front: view(x, z), top: view(x, y), right: view(y, z), iso: view(iso.0, iso.1) }
}

/// The 4 x 1 x 2 in block of the measured example, with its isometric view's size.
fn example() -> Extents {
    block_part(4.0 * IN, IN, 2.0 * IN, (0.09, 0.093))
}

fn ask(scales: &[f64], scale: Option<f64>) -> Request<'_> {
    Request { scales, scale, dimensions: true }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_frames_give_the_size_and_centre_at_scale_one() {
    // At 1:2, geometry 0.1 x 0.05 m drawn 0.05 x 0.025, its centre 0.004 right and 0.002 below
    // the origin on the sheet.
    let m = VIEW_MARGIN_M;
    let crops = Crops {
        left: 0.025 - 0.004 + m,
        right: 0.025 + 0.004 + m,
        top: 0.0125 - 0.002 + m,
        bottom: 0.0125 + 0.002 + m,
    };
    let b = ViewBox::from_crops(crops, 0.5);
    assert!(close(b.width, 0.1) && close(b.height, 0.05), "{b:?}");
    assert!(close(b.dx, 0.008) && close(b.dy, -0.004), "{b:?}");
    assert!(b.has_geometry());
}

#[test]
fn an_empty_frame_has_no_geometry() {
    let m = VIEW_MARGIN_M;
    let crops = Crops { left: m, right: m, top: m, bottom: m };
    let b = ViewBox::from_crops(crops, 1.0);
    assert_eq!((b.width, b.height), (0.0, 0.0));
    assert!(!b.has_geometry());
}

#[test]
fn the_example_fits_at_full_size_with_the_views_aligned() {
    let p = plan(&room(SheetSize::AnsiB), &example(), &ask(&ANSI_SCALES, None));
    assert_eq!((p.scale, p.fits, p.best), (1.0, true, Some(1.0)), "{p:?}");
    assert!(close(p.top.0, p.front.0) && p.top.1 > p.front.1, "{p:?}");
    assert!(close(p.right.1, p.front.1) && p.right.0 > p.front.0, "{p:?}");
    assert!(p.iso.0 > p.right.0 && p.iso.1 > p.right.1, "{p:?}");
    // The space above the right view is lower than the isometric view at full size.
    assert_eq!((p.iso_scale, p.iso_fits), (0.5, true), "{p:?}");
}

#[test]
fn the_flat_views_stay_inside_the_border_and_clear_of_the_corner_tables() {
    let r = room(SheetSize::AnsiB);
    let e = example();
    let at = plan(&r, &e, &ask(&ANSI_SCALES, None));
    let b = fitting(&r, &e, (at.scale, Gaps::new(true))).unwrap();
    let inside = r.inside();
    for cover in b.covers {
        assert!(cover.within(&inside), "{cover:?}");
        for table in r.obstacles() {
            assert!(!cover.overlaps(&table), "{cover:?} {table:?}");
        }
    }
}

#[test]
fn the_scale_follows_the_sheets_standard() {
    let large = block_part(1.0, 0.25, 0.5, (0.9, 0.9));
    let iso = plan(&room(SheetSize::IsoA3), &large, &ask(&ISO_SCALES, None));
    assert_eq!(iso.best, Some(0.1), "{iso:?}");
    let ansi = plan(&room(SheetSize::AnsiB), &large, &ask(&ANSI_SCALES, None));
    assert_eq!(ansi.best, Some(0.125), "{ansi:?}");
}

#[test]
fn a_tiny_part_gets_the_largest_scale_and_a_huge_one_the_smallest_without_a_fit() {
    let tiny = block_part(0.001, 0.001, 0.001, (0.001, 0.001));
    let p = plan(&room(SheetSize::AnsiB), &tiny, &ask(&ANSI_SCALES, None));
    assert_eq!((p.scale, p.fits, p.iso_scale), (8.0, true, 8.0), "{p:?}");

    let huge = block_part(20.0, 5.0, 10.0, (20.0, 20.0));
    let p = plan(&room(SheetSize::AnsiB), &huge, &ask(&ANSI_SCALES, None));
    assert_eq!((p.scale, p.fits, p.best), (0.031_25, false, None), "{p:?}");
    assert_eq!((p.iso_scale, p.iso_fits), (0.031_25, false), "{p:?}");
}

#[test]
fn an_asked_scale_is_kept_and_says_whether_it_fits() {
    let r = room(SheetSize::AnsiB);
    let p = plan(&r, &example(), &ask(&ANSI_SCALES, Some(4.0)));
    assert_eq!((p.scale, p.fits, p.best), (4.0, false, Some(1.0)), "{p:?}");
    let p = plan(&r, &example(), &ask(&ANSI_SCALES, Some(0.3)));
    assert_eq!((p.scale, p.fits), (0.3, true), "{p:?}");
    assert!(p.iso_scale <= 0.3, "{p:?}");
}

#[test]
fn a_centre_off_the_origin_moves_the_origin_by_its_offset() {
    let r = room(SheetSize::AnsiB);
    let centred = example();
    let mut shifted = centred;
    shifted.front.dx = 0.01;
    shifted.front.dy = -0.02;
    let a = plan(&r, &centred, &ask(&ANSI_SCALES, None));
    let b = plan(&r, &shifted, &ask(&ANSI_SCALES, None));
    assert_eq!(a.scale, b.scale);
    assert!(close(a.front.0 - b.front.0, 0.01 * a.scale), "{a:?} {b:?}");
    assert!(close(a.front.1 - b.front.1, -0.02 * a.scale), "{a:?} {b:?}");
    assert_eq!(a.top, b.top);
}

#[test]
fn without_dimensions_the_scale_is_never_smaller() {
    let r = room(SheetSize::AnsiA);
    for size in [0.02, 0.05, 0.08, 0.12, 0.3, 0.7, 1.5] {
        let e = block_part(size, size / 3.0, size / 2.0, (size, size));
        let with = plan(&r, &e, &ask(&ANSI_SCALES, None));
        let without = plan(&r, &e, &Request { dimensions: false, ..ask(&ANSI_SCALES, None) });
        assert!(without.scale >= with.scale, "{size}: {with:?} {without:?}");
    }
}

#[test]
fn a_view_exactly_on_the_border_fits_in_spite_of_rounding() {
    // Solid Edge's centred crops of a 40 x 1 x 1 mm bar give sizes a hair over the true ones.
    let bar = block_part(0.040_000_000_000_000_01, 0.001, 0.001, (0.03, 0.03));
    let p = plan(&room(SheetSize::AnsiC), &bar, &ask(&ANSI_SCALES, None));
    assert!(p.fits, "{p:?}");
    let inside = Rect { left: 0.02, bottom: 0.02, right: 0.4, top: 0.3 };
    let rounded = Rect { left: 0.02 - 1e-16, ..inside };
    assert!(rounded.within(&inside));
    assert!(!Rect { left: 0.019, ..inside }.within(&inside));
}

#[test]
fn rectangles_overlap_only_when_they_share_area() {
    let a = Rect { left: 0.0, bottom: 0.0, right: 1.0, top: 1.0 };
    let touching = Rect { left: 1.0, bottom: 0.0, right: 2.0, top: 1.0 };
    let crossing = Rect { left: 0.5, bottom: 0.5, right: 2.0, top: 2.0 };
    assert!(!a.overlaps(&touching) && a.overlaps(&crossing));
    assert!(Rect { left: 0.2, bottom: 0.2, right: 0.8, top: 0.8 }.within(&a));
    assert!(!crossing.within(&a));
}
