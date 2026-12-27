//! Full-window capture policy shared by the Windows worker and portable tests.
//! Captures the guest's own window frame and titlebar (without host double borders)
//! and crops out Windows 10/11's invisible DWM shadow/resize margins.
const PW_RENDERFULLCONTENT: u32 = 2;

/// A failed paint returns None. A successful paint of an entirely zero DIB
/// can mean unsupported composition, so try the classic full-window path once.
/// Real black content must not freeze the window on the previous frame.
pub fn render(mut paint: impl FnMut(u32) -> Option<bool>) -> bool {
    match paint(PW_RENDERFULLCONTENT) {
        Some(true) => true,
        _ => paint(0).is_some(),
    }
}

/// Visible window rectangle `(left, top, right, bottom)` in screen coordinates.
/// Uses `DWMWA_EXTENDED_FRAME_BOUNDS` clamped inside `GetWindowRect` so invisible
/// Windows 10/11 drop-shadow gutters are stripped while keeping the guest's own
/// visible borders and titlebar intact.
pub fn visible_bounds(
    outer: (i32, i32, i32, i32),
    extended: Option<(i32, i32, i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    let (ol, ot, or, ob) = outer;
    if or <= ol || ob <= ot {
        return None;
    }
    if let Some((el, et, er, eb)) = extended {
        let l = el.clamp(ol, or);
        let t = et.clamp(ot, ob);
        let r = er.clamp(l, or);
        let b = eb.clamp(t, ob);
        if r > l && b > t {
            return Some((l, t, r, b));
        }
    }
    Some(outer)
}

/// Standard Windows DPI scale percentages supported by DisplayConfig.
#[cfg(test)]
pub const WINDOWS_DPI_STEPS: &[u32] = &[100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

/// Nearest standard Windows DPI step index for a host scale percentage (e.g. 150 -> index 2).
#[cfg(test)]
pub fn nearest_dpi_step(percent: u32) -> usize {
    WINDOWS_DPI_STEPS
        .iter()
        .enumerate()
        .min_by_key(|(_, &step)| step.abs_diff(percent))
        .map_or(0, |(idx, _)| idx)
}

/// Scale logical host dimensions to guest physical pixels using the guest window's DPI,
/// clamped to protocol frame bounds while preserving aspect ratio.
pub fn guest_pixel_size(logical_w: u32, logical_h: u32, guest_dpi: u32) -> (i32, i32) {
    let dpi = if guest_dpi >= 96 { guest_dpi } else { 96 };
    let scale = (dpi as f64 / 96.0)
        .min(apps_wire::MAX_WIDTH as f64 / logical_w.max(1) as f64)
        .min(apps_wire::MAX_HEIGHT as f64 / logical_h.max(1) as f64);
    let w = ((logical_w as f64 * scale).round() as i32).clamp(100, apps_wire::MAX_WIDTH as i32);
    let h = ((logical_h as f64 * scale).round() as i32).clamp(100, apps_wire::MAX_HEIGHT as i32);
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composited_window_uses_one_paint_with_guest_chrome() {
        let mut calls = Vec::new();
        assert!(render(|flags| {
            calls.push(flags);
            Some(true)
        }));
        assert_eq!(calls, [2]);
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
                assert_eq!(calls, [2, 0]);
            }
        }
    }

    #[test]
    fn visible_bounds_strips_invisible_dwm_shadow_margins() {
        assert_eq!(
            visible_bounds((93, 100, 907, 707), Some((100, 100, 900, 700))),
            Some((100, 100, 900, 700))
        );
        assert_eq!(visible_bounds((0, 0, 800, 600), None), Some((0, 0, 800, 600)));
        assert_eq!(visible_bounds((10, 10, 10, 10), None), None);
    }

    #[test]
    fn dpi_step_and_guest_pixel_size_match_host_logical_scale() {
        assert_eq!(nearest_dpi_step(100), 0);
        assert_eq!(nearest_dpi_step(125), 1);
        assert_eq!(nearest_dpi_step(150), 2);
        assert_eq!(nearest_dpi_step(200), 4);
        assert_eq!(guest_pixel_size(1000, 600, 96), (1000, 600));
        assert_eq!(guest_pixel_size(1000, 600, 144), (1500, 900));
        assert_eq!(guest_pixel_size(1000, 600, 192), (2000, 1200));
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
