//! Module: lightning.manager.tests.look
//! Purpose: Check the colours and styles.
//! Created: 2026-12-25
//! Architecture: Works on the generated style text and on plain pixels.
use crate::{
    layers::{fill_corners, soften},
    look::{mix, Look},
    sky::Shape,
};
use hextk::{geometry::PixelRect, surface::RgbaPixel};

/// Colour names after a marker, without repeats.
fn names<'a>(css: &'a str, marker: &str) -> Vec<&'a str> {
    let mut found: Vec<&str> = css
        .match_indices(marker)
        .map(|(at, _)| {
            let name = &css[at + marker.len() - "ql_".len()..];
            let end = name.find(|letter: char| !letter.is_alphanumeric() && letter != '_');
            &name[..end.unwrap_or(name.len())]
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn every_named_colour_is_defined() {
    for dark in [false, true] {
        let css = Look {
            dark,
            ..Look::default()
        }
        .css();
        let defined = names(&css, "@define-color ql_");
        let used = names(&css, "@ql_");
        assert!(!used.is_empty());

        for name in used {
            assert!(defined.contains(&name), "{name}");
        }
    }
}

#[test]
fn colours_blend_by_weight() {
    assert_eq!(mix(0x102030, 0xffffff, 1.0), 0x102030);
    assert_eq!(mix(0x102030, 0xffffff, 0.0), 0xffffff);
    assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x808080);
}

#[test]
fn softening_spreads_a_point_and_keeps_flat_areas() {
    const SIZE: usize = 9;
    let black = RgbaPixel::new(0, 0, 0, u8::MAX);
    let mut pixels = vec![black; SIZE * SIZE];
    soften(&mut pixels, SIZE, SIZE);
    assert!(pixels.iter().all(|pixel| *pixel == black));

    let middle = SIZE * SIZE / 2;
    pixels[middle] = RgbaPixel::new(u8::MAX, 0, 0, u8::MAX);
    soften(&mut pixels, SIZE, SIZE);
    assert!(pixels[middle].red < u8::MAX);
    assert!(pixels[middle + 1].red > 0);
    assert_eq!(pixels[0], black);
}

#[test]
fn transparent_corners_take_their_rows_nearest_colour() {
    let colour = |red| RgbaPixel::new(red, 0, 0, u8::MAX);
    let none = RgbaPixel::TRANSPARENT;
    let mut pixels = vec![none, colour(1), colour(2), none, none, none, none, none];
    fill_corners(&mut pixels, 4);
    assert_eq!(
        pixels,
        [
            colour(1),
            colour(1),
            colour(2),
            colour(2),
            none,
            none,
            none,
            none
        ]
    );
}

#[test]
fn an_opaque_shape_hides_everything_but_its_corners() {
    let part = |x, y, width, height| PixelRect::new(x, y, width, height).unwrap();
    let shape = Shape {
        area: part(100, 50, 200, 100),
        radius: 12,
    };

    assert!(shape.hides(part(100, 62, 200, 76)));
    assert!(shape.hides(part(112, 50, 176, 100)));
    assert!(!shape.hides(part(100, 50, 200, 20)));
    assert!(!shape.hides(part(99, 80, 20, 20)));
    assert!(!shape.hides(part(290, 80, 11, 20)));
}
