//! Module: lightning.manager.tests.direct
//! Purpose: Check how guest GPU buffers are described to the window.
//! Created: 2026-12-25
//! Architecture: Plain files stand in for GPU memory because nothing here reads pixels.
use crate::display::direct::Buffers;
use hextk::{geometry::PixelRect, DRM_FORMAT_ARGB8888, DRM_FORMAT_XRGB8888};
use lightning_protocol::viewer_wire::ScanoutDmabufPayload;
use std::{os::fd::OwnedFd, sync::Arc};

const WIDTH: u32 = 64;
const HEIGHT: u32 = 48;
const TILED: u64 = 0x0200_0000_0000_0001;

fn layout() -> ScanoutDmabufPayload {
    ScanoutDmabufPayload {
        width: WIDTH,
        height: HEIGHT,
        backing_width: WIDTH,
        backing_height: HEIGHT,
        fourcc: DRM_FORMAT_ARGB8888,
        num_planes: 1,
        y0_top: 1,
        strides: [WIDTH * 4, 0, 0, 0],
        ..Default::default()
    }
}

fn buffer() -> Vec<Arc<OwnedFd>> {
    vec![Arc::new(tempfile::tempfile().unwrap().into())]
}

#[test]
fn a_buffer_keeps_its_number_when_the_guest_shows_it_again() {
    let mut buffers = Buffers::default();
    let (first, second) = (buffer(), buffer());
    let number = buffers.frame(&layout(), &first, false).unwrap().buffer_id();
    let other = buffers.frame(&layout(), &second, false).unwrap().buffer_id();
    let again = vec![Arc::new(first[0].try_clone().unwrap())];

    assert_ne!(number, other);
    assert_eq!(
        buffers.frame(&layout(), &again, false).unwrap().buffer_id(),
        number
    );
}

#[test]
fn a_buffer_with_a_new_layout_gets_a_new_number() {
    let mut buffers = Buffers::default();
    let file = buffer();
    let number = buffers.frame(&layout(), &file, false).unwrap().buffer_id();
    let smaller = ScanoutDmabufPayload {
        height: HEIGHT / 2,
        ..layout()
    };

    assert_ne!(
        buffers.frame(&smaller, &file, false).unwrap().buffer_id(),
        number
    );
}

#[test]
fn the_shown_part_counts_from_the_top_of_a_flipped_buffer() {
    let part = ScanoutDmabufPayload {
        x: 8,
        y: 4,
        width: 32,
        height: 16,
        ..layout()
    };
    let flipped = ScanoutDmabufPayload { y0_top: 0, ..part };
    let shown = |meta| {
        let frame = Buffers::default().frame(&meta, &buffer(), false).unwrap();
        (frame.effective_crop(), frame.y_inverted())
    };

    assert_eq!(shown(part), (PixelRect::new(8, 4, 32, 16).unwrap(), false));
    assert_eq!(
        shown(flipped),
        (PixelRect::new(8, 28, 32, 16).unwrap(), true)
    );
}

#[test]
fn a_guest_screen_is_never_transparent() {
    let frame = Buffers::default().frame(&layout(), &buffer(), false).unwrap();

    assert_eq!(frame.fourcc(), DRM_FORMAT_XRGB8888);
}

#[test]
fn tiled_modifiers_require_modifier_support_and_empty_messages_are_refused() {
    let tiled = ScanoutDmabufPayload {
        modifier: TILED,
        ..layout()
    };

    assert!(Buffers::default().frame(&tiled, &buffer(), false).is_err());
    assert_eq!(
        Buffers::default()
            .frame(&tiled, &buffer(), true)
            .unwrap()
            .modifier(),
        TILED
    );
    assert!(Buffers::default().frame(&layout(), &[], true).is_err());
}
