//! Client-only capture policy shared by the Windows worker and portable tests.
const PW_CLIENTONLY: u32 = 1;
const PW_RENDERFULLCONTENT: u32 = 2;

/// A failed paint returns None. A successful paint of an entirely zero DIB
/// can mean unsupported composition, so try the classic client path once.
/// Real black content must not freeze the window on the previous frame.
pub fn render(mut paint: impl FnMut(u32) -> Option<bool>) -> bool {
    match paint(PW_CLIENTONLY | PW_RENDERFULLCONTENT) {
        Some(true) => true,
        _ => paint(PW_CLIENTONLY).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composited_client_uses_one_paint_without_guest_chrome() {
        let mut calls = Vec::new();
        assert!(render(|flags| {
            calls.push(flags);
            Some(true)
        }));
        assert_eq!(calls, [3]);
    }

    #[test]
    fn retry_blank_or_unsupported_paint_without_exposing_other_windows() {
        for first in [None, Some(false)] {
            for retry in [Some(true), Some(false), None] {
                let mut calls = Vec::new();
                assert_eq!(
                    render(|flags| {
                        calls.push(flags);
                        if calls.len() == 1 {
                            first
                        } else {
                            retry
                        }
                    }),
                    retry.is_some()
                );
                assert_eq!(calls, [3, 1]);
            }
        }
    }
}

use lightning_protocol::apps_wire::{self, Frame};

/// Keep independent document windows and modal dialogs shareable. PopupHost
/// labels a WinUI surface, not a new document.
pub fn popup(class: &str, title: &str, style: u32) -> bool {
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_CAPTION: u32 = 0x00c0_0000;
    apps_wire::popup_title(title)
        || matches!(
            class,
            "#32768"
                | "ComboLBox"
                | "tooltips_class32"
                | "PopupHost"
                | "Microsoft.UI.Content.PopupWindowSiteBridge"
                | "Xaml_WindowedPopupClass"
        )
        || (style & (WS_POPUP | WS_CAPTION) == WS_POPUP && title.is_empty() && class != "#32770")
}

pub fn caption_overlap(bottom: i32, inset: i32, height: i32) -> i32 {
    let overlap = bottom.saturating_sub(inset);
    if (3..=256).contains(&overlap) && overlap < height {
        overlap
    } else {
        0
    }
}

/// A menu can extend off any edge of its owner's client area. Use the real
/// screen offset rather than stretching the menu to fit its parent's frame.
pub fn overlay(frame: &mut Frame, bgra: &[u8], width: usize, x: i32, y: i32) {
    if width == 0 || !bgra.iter().any(|&c| c != 0) {
        return;
    }
    // PrintWindow may return opaque GDI pixels with an unused alpha byte.
    let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
    for (row, bytes) in bgra.chunks_exact(width * 4).enumerate() {
        let dy = y + row as i32;
        if !(0..frame.height as i32).contains(&dy) {
            continue;
        }
        // A WinUI popup may have a much larger, unpainted backing surface.
        // GDI sometimes leaves alpha at zero even for text. Strip only the
        // empty row margins in that case so black glyphs inside survive.
        let (start, end) = if has_alpha {
            (0, width)
        } else {
            let painted = |p: &[u8]| p != [0; 4];
            let mut row = bytes.chunks_exact(4);
            let Some(left) = row.position(painted) else {
                continue;
            };
            let right = bytes.chunks_exact(4).rposition(painted).unwrap();
            (left, right + 1)
        };
        for (index, p) in bytes[start * 4..end * 4].chunks_exact(4).enumerate() {
            let col = start + index;
            let dx = x + col as i32;
            if !(0..frame.width as i32).contains(&dx) || (has_alpha && p[3] == 0) {
                continue;
            }
            let i = (dy as usize * frame.width as usize + dx as usize) * 3;
            frame.rgb[i..i + 3].copy_from_slice(&[p[2], p[1], p[0]]);
        }
    }
}

#[cfg(test)]
mod popup_tests {
    use super::*;
    #[test]
    fn menu_is_part_of_owner_but_documents_and_dialogs_remain_independent() {
        assert!(popup("WinUI", "PopupHost", 0));
        assert!(popup("#32768", "", 0));
        assert!(!popup("#32770", "Save as", 0x80c0_0000));
        assert!(!popup("Notepad", "Document", 0x00cf_0000));
        assert_eq!(caption_overlap(32, 32, 600), 0);
        assert_eq!(caption_overlap(32, 2, 600), 30);
        assert_eq!(caption_overlap(2000, 2, 600), 0);
    }

    #[test]
    fn menu_clips_to_its_owner_and_preserves_transparent_pixels() {
        let mut frame = Frame {
            id: 1,
            width: 3,
            height: 2,
            rgb: vec![42; 18],
        };
        overlay(
            &mut frame,
            &[0, 0, 0, 0, 1, 2, 3, 255, 0, 0, 0, 0],
            3,
            -1,
            1,
        );
        assert_eq!(&frame.rgb[9..12], &[3, 2, 1]);
        assert_eq!(&frame.rgb[12..], &[42; 6]);
        assert_eq!(&frame.rgb[..9], &[42; 9]);
        overlay(&mut frame, &[4, 5, 6, 0, 7, 8, 9, 0], 2, 2, 0);
        assert_eq!(&frame.rgb[6..9], &[6, 5, 4]);
        overlay(&mut frame, &[0, 0, 0, 0, 5, 5, 5, 0, 0, 0, 0, 0], 3, 0, 1);
        assert_eq!(&frame.rgb[9..], &[3, 2, 1, 5, 5, 5, 42, 42, 42]);
    }
}
