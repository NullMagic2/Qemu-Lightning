//! Module: lightning.manager.tests.pointer
//! Purpose: Check pointer positions in seamless windows.
//! Created: 2026-12-25
//! Architecture: Maps window positions to the shared coordinate range.
use crate::seamless::map_pointer;

const VIEW: (i32, i32) = (1000, 1000);
const PICTURE: (i32, i32) = (200, 100);

#[test]
fn positions_outside_the_picture_are_ignored() {
    assert_eq!(map_pointer(VIEW, PICTURE, (500.0, 100.0)), None);
    assert_eq!(map_pointer(VIEW, PICTURE, (500.0, 900.0)), None);
    assert_eq!(map_pointer((0, 0), PICTURE, (0.0, 0.0)), None);
}

#[test]
fn the_picture_covers_the_whole_range() {
    assert_eq!(map_pointer(VIEW, PICTURE, (0.0, 250.0)), Some((0, 0)));
    let (x, y) = map_pointer(VIEW, PICTURE, (500.0, 500.0)).unwrap();
    let (right, bottom) = map_pointer(VIEW, PICTURE, (999.99, 749.99)).unwrap();
    assert!(right.abs_diff(2 * x) <= 2 && bottom.abs_diff(2 * y) <= 2);
}
