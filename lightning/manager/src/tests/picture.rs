//! Module: lightning.manager.tests.picture
//! Purpose: Check scaling, strips and placement of the guest picture.
//! Created: 2026-12-25
//! Architecture: Uses small generated pictures.
use crate::{
    display::picture::{
        place, stretch, strips, strips_cached, touched, Area, Order, Source, StripCache, Target,
        PIXEL_BYTES,
    },
    tiles::logical,
};
use hextk::GdkRectangle;

const WIDTH: u32 = 8;
const HEIGHT: u32 = 256;

/// Each row has its own number in the first channel.
fn rows() -> Vec<u8> {
    (0..HEIGHT)
        .flat_map(|y| [y as u8, 1, 2, 0].repeat(WIDTH as usize))
        .collect()
}

fn source(bytes: &[u8], order: Order, flipped: bool) -> Source<'_> {
    Source {
        width: WIDTH,
        height: HEIGHT,
        stride: WIDTH as usize * PIXEL_BYTES,
        order,
        flipped,
        bytes,
    }
}

fn target(width: u32, height: u32) -> Target {
    Target {
        width,
        height,
        radius: 0,
        step: 1,
        fill_text: false,
    }
}

const ALL: Area = Area {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

#[test]
fn unscaled_pixels_are_copied_exactly() {
    let bytes = rows();

    for flipped in [false, true] {
        let made = strips(
            &source(&bytes, Order::Red, flipped),
            ALL,
            target(WIDTH, HEIGHT),
        );
        let mut next = 0;

        for strip in &made {
            assert_eq!(strip.area.y, next);
            next += strip.area.height;

            for y in 0..strip.area.height {
                let pixel = strip.pixels.surface().pixel(3, y).unwrap();
                let row = strip.area.y + y;
                let expected = if flipped { HEIGHT - 1 - row } else { row };
                assert_eq!((u32::from(pixel.red), pixel.green), (expected, 1));
                assert_eq!((pixel.blue, pixel.alpha), (2, u8::MAX));
            }
        }
        assert_eq!(next, HEIGHT);
    }
}

#[test]
fn blue_first_pixels_are_swapped() {
    let bytes = rows();
    let made = strips(
        &source(&bytes, Order::Blue, false),
        ALL,
        target(WIDTH, HEIGHT),
    );
    let pixel = made[0].pixels.surface().pixel(0, 9).unwrap();
    assert_eq!((pixel.red, pixel.green, pixel.blue), (2, 1, 9));
}

#[test]
fn a_small_change_makes_few_strips() {
    let bytes = rows();
    let changed = Area {
        x: 0,
        y: 100,
        width: 1,
        height: 1,
    };
    let picture = source(&bytes, Order::Red, false);
    let made = strips(&picture, changed, target(WIDTH, HEIGHT));
    assert_eq!(made.len(), 1);
    assert!(made[0].area.y <= 100 && 100 < made[0].area.y + made[0].area.height);
    assert!(strips(&picture, Area::default(), target(WIDTH, HEIGHT)).is_empty());
}

#[test]
fn a_partial_update_equals_a_full_one() {
    let bytes = rows();
    let picture = source(&bytes, Order::Red, false);
    let size = target(13, 611);
    let full = strips(&picture, ALL, size);

    for y in (0..HEIGHT).step_by(17) {
        let changed = Area {
            y,
            height: 5.min(HEIGHT - y),
            ..ALL
        };

        for strip in strips(&picture, changed, size) {
            let same = full.iter().find(|other| other.area == strip.area).unwrap();
            let (new, old) = (strip.pixels.surface(), same.pixels.surface());

            for row in 0..strip.area.height {
                assert_eq!(new.pixel(5, row), old.pixel(5, row));
            }
        }
    }
}

#[test]
fn the_picture_keeps_its_shape_in_the_middle() {
    let wide = place(1920, 1080, target(1000, 1000));
    assert_eq!((wide.width, wide.height), (1000, 562));
    assert_eq!((wide.x, wide.y), (0, 219));
    let tall = place(1080, 1920, target(1000, 1000));
    assert_eq!((tall.width, tall.height), (562, 1000));
    assert!(place(0, 0, target(1000, 1000)).is_empty());
    assert!(place(1920, 1080, target(0, 0)).is_empty());
}

#[test]
fn stretching_ignores_the_shape() {
    let bytes = rows();
    let made = stretch(&source(&bytes, Order::Red, false), target(40, 90));
    let height: u32 = made.iter().map(|strip| strip.area.height).sum();
    assert_eq!(height, 90);
    assert!(made.iter().all(|strip| strip.area.width == 40));
}

#[test]
fn rounded_corners_are_clear() {
    let bytes = rows();
    let size = Target {
        radius: 3,
        ..target(WIDTH, HEIGHT)
    };
    let made = strips(&source(&bytes, Order::Red, false), ALL, size);
    let first = made[0].pixels.surface();
    assert_eq!(first.pixel(0, 0).unwrap().alpha, 0);
    assert_eq!(first.pixel(4, 0).unwrap().alpha, u8::MAX);
    assert_eq!(first.pixel(0, 10).unwrap().alpha, u8::MAX);
}

#[test]
fn fitted_picture_rounds_its_own_corners_on_either_axis() {
    let bytes = rows();
    for (width, height) in [(WIDTH + 60, HEIGHT), (WIDTH, HEIGHT + 60)] {
        let size = Target { radius: 3, ..target(width, height) };
        let made = strips(&source(&bytes, Order::Red, false), ALL, size);
        let first = made.first().unwrap().pixels.surface();
        let last = made.last().unwrap();
        assert_eq!(first.pixel(0, 0).unwrap().alpha, 0);
        assert_eq!(last.pixels.surface().pixel(WIDTH - 1, last.area.height - 1).unwrap().alpha, 0);
        assert_eq!(first.pixel(4, 0).unwrap().alpha, u8::MAX);
    }
}

#[test]
fn damage_is_merged_and_clipped() {
    let one = Area {
        x: 1,
        y: 2,
        width: 3,
        height: 4,
    };
    let two = Area {
        x: 10,
        y: 0,
        width: 5,
        height: 1,
    };
    let both = Area {
        x: 1,
        y: 0,
        width: 14,
        height: 6,
    };
    assert_eq!(one.union(two), both);
    assert_eq!(Area::default().union(one), one);
    assert_eq!(
        both.clipped(8, 3),
        Area {
            x: 1,
            y: 0,
            width: 7,
            height: 3
        }
    );
    assert!(both.clipped(1, 1).is_empty());
}

#[test]
fn physical_strips_land_on_logical_pixels() {
    let area = Area {
        x: 0,
        y: 65,
        width: 101,
        height: 65,
    };
    let expected = GdkRectangle {
        x: 0,
        y: 52,
        width: 81,
        height: 52,
    };
    assert_eq!(logical(area, (5, 4)), expected);
}

#[test]
fn a_change_touches_its_scaled_place_and_the_pixels_around_it() {
    let placed = Area {
        x: 10,
        y: 20,
        width: 200,
        height: 100,
    };
    let change = Area {
        x: 50,
        y: 25,
        width: 10,
        height: 5,
    };

    assert_eq!(
        touched(change, (400, 200), placed),
        Area {
            x: 34,
            y: 31,
            width: 7,
            height: 5,
        }
    );
    assert!(touched(Area::default(), (400, 200), placed).is_empty());
}

#[test]
fn strip_cache_skips_unchanged_strips() {
    let mut bytes = rows();
    let mut cache = StripCache::default();
    let size = target(WIDTH, HEIGHT);

    let first = strips_cached(&source(&bytes, Order::Red, false), ALL, size, &mut cache);
    assert_eq!(first.len(), 4);

    // Identical full-frame damage produces zero strips.
    let second = strips_cached(&source(&bytes, Order::Red, false), ALL, size, &mut cache);
    assert!(second.is_empty());

    // Mutate a single pixel in row 100 (second strip: y = 64..128) -> only that strip rebuilds.
    let offset = 100 * WIDTH as usize * PIXEL_BYTES;
    bytes[offset] = bytes[offset].wrapping_add(1);
    let third = strips_cached(&source(&bytes, Order::Red, false), ALL, size, &mut cache);
    assert_eq!(third.len(), 1);
    assert_eq!(third[0].area.y, 64);

    // Target radius change invalidates cache and rebuilds all strips.
    let rounded = Target { radius: 3, ..size };
    let fourth = strips_cached(&source(&bytes, Order::Red, false), ALL, rounded, &mut cache);
    assert_eq!(fourth.len(), 4);
}

#[test]
fn only_fullscreen_text_fills_the_entire_display() {
    let window = target(1920, 1080);
    let full = Target { fill_text: true, ..window };
    for (w, h) in [(720, 400), (640, 350), (1056, 400), (640, 480)] {
        let whole = Area { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(place(w, h, full.for_mode(true)), whole);
        assert_ne!(place(w, h, window.for_mode(true)), whole);
        assert_eq!(place(w, h, full.for_mode(false)), place(w, h, window));
        assert!(full.for_mode(true).nearest(w, h));
        assert!(!full.for_mode(false).nearest(w, h));
    }
    assert!(!full.for_mode(true).nearest(2048, 768));
}

#[test]
fn enlarged_text_preserves_glyph_edges_and_last_row() {
    let bytes = [0, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0];
    let source = Source {
        width: 2, height: 2, order: Order::Red, stride: 8, flipped: false, bytes: &bytes,
    };
    let screen = Target { fill_text: true, ..target(17, 5) };
    let area = Area { x: 0, y: 0, width: 2, height: 2 };
    let made = strips(&source, area, screen);
    assert_eq!(made.len(), 1);
    for y in 0..5 {
        for x in 0..17 {
            let pixel = made[0].pixels.surface().pixel(x, y).unwrap();
            assert_eq!(pixel.red, if (x >= 8) ^ (y >= 2) { 255 } else { 0 });
        }
    }
}
