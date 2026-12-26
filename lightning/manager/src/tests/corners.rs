//! Module: lightning.manager.tests.corners
//! Purpose: Check the window outline used where the desktop cannot blend corners.
//! Created: 2026-12-25
//! Architecture: Works on plain rectangles, without a display.
use crate::corners::outline;

const SIZE: (u32, u32) = (100, 60);
const RADIUS: u32 = 20;

/// Whether the outline holds a pixel.
fn holds(x: i64, y: i64) -> bool {
    outline(SIZE, RADIUS)
        .unwrap()
        .iter()
        .any(|part| part.x() <= x && x < part.right() && part.y() <= y && y < part.bottom())
}

#[test]
fn all_four_corners_are_cut_alike() {
    let (right, bottom) = (i64::from(SIZE.0) - 1, i64::from(SIZE.1) - 1);

    for (x, y, kept) in [(0, 0, false), (4, 4, false), (7, 7, true), (0, 20, true)] {
        for (x, y) in [
            (x, y),
            (right - x, y),
            (x, bottom - y),
            (right - x, bottom - y),
        ] {
            assert_eq!(holds(x, y), kept, "{x},{y}");
        }
    }
    assert!(holds(50, 0) && holds(50, bottom));
}

#[test]
fn a_square_outline_is_the_whole_window() {
    let rows = outline(SIZE, 0).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].width(), rows[0].height()), SIZE);
}

#[test]
fn a_tiny_window_keeps_its_middle() {
    assert!(!outline((3, 3), RADIUS).unwrap().is_empty());
}
