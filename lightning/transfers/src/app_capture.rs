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

/// PrintWindow can paint pixels behind the taskbar that SendInput cannot reach.
/// Fit the visible frame uniformly to preserve exact aspect ratio and slide it only as far as necessary.
pub fn fit_work_area(
    origin: (i32, i32),
    size: (i32, i32),
    work: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let (left, top, right, bottom) = work;
    let max_w = (right - left).max(1);
    let max_h = (bottom - top).max(1);
    let req_w = size.0.max(1);
    let req_h = size.1.max(1);
    let scale = 1.0f64
        .min(max_w as f64 / req_w as f64)
        .min(max_h as f64 / req_h as f64);
    let w = ((req_w as f64 * scale).round() as i32).clamp(1, max_w);
    let h = ((req_h as f64 * scale).round() as i32).clamp(1, max_h);
    (origin.0.clamp(left, right - w), origin.1.clamp(top, bottom - h), w, h)
}

#[cfg(test)]
mod tests {
    #[test]
    fn resize_keeps_the_bottom_row_above_the_taskbar() {
        let work = (0, 0, 1280, 672);
        assert_eq!(fit_work_area((75, 50), (960, 1008), work), (75, 0, 640, 672));
        assert_eq!(fit_work_area((840, 300), (640, 450), work), (640, 222, 640, 450));
        assert_eq!(fit_work_area((40, 70), (640, 450), work), (40, 70, 640, 450));
        assert_eq!(fit_work_area((-50, -80), (800, 400), (-1280, 40, 0, 720)), (-800, 40, 800, 400));
        // Diagonal resize at 175% DPI (168) on 1920x1080 (work height 996) keeps 1:1 proportions.
        let (_, _, w, h) = fit_work_area((80, 60), guest_pixel_size(1024, 739, 168), (0, 0, 1920, 996));
        assert_eq!((w, h), (1380, 996));
    }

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
    fn guest_pixel_size_matches_host_logical_scale() {
        assert_eq!(guest_pixel_size(1000, 600, 96), (1000, 600));
        assert_eq!(guest_pixel_size(1000, 600, 144), (1500, 900));
        assert_eq!(guest_pixel_size(1000, 600, 192), (2000, 1200));
    }
}

use lightning_protocol::apps_wire::{self, Frame};

/// Keep one comparison frame per shared window and recycle the old RGB storage.
#[derive(Default)]
pub struct FrameCache {
    frames: Vec<Frame>,
    spare: Vec<u8>,
}

impl FrameCache {
    pub fn buffer(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.spare)
    }

    pub fn update(&mut self, frame: Frame, force: bool) -> Option<&Frame> {
        let old = self.frames.iter().position(|f| f.id == frame.id)
            .or_else(|| (self.frames.len() == apps_wire::MAX_SHARED).then_some(0));
        if let Some(index) = old {
            let old = self.frames.remove(index);
            let unchanged = !force && (old.id, old.width, old.height, old.dpi)
                == (frame.id, frame.width, frame.height, frame.dpi) && old.rgb == frame.rgb;
            self.spare = old.rgb;
            self.frames.push(frame);
            if unchanged { return None; }
        } else {
            self.frames.push(frame);
        }
        self.frames.last()
    }
}

#[test]
fn unchanged_frames_skip_the_pipe_and_resharing_forces_a_frame() {
    let mut cache = FrameCache::default();
    let mut f = Frame { id: 1, width: 1, height: 1, dpi: 96, rgb: vec![0; 3] };
    assert!(cache.update(f.clone(), false).is_some());
    assert!(cache.update(f.clone(), false).is_none());
    assert_eq!(cache.buffer().len(), 3);
    assert!(cache.update(f.clone(), true).is_some());
    f.dpi = 144;
    assert!(cache.update(f.clone(), false).is_some());
    f.rgb[0] = 1;
    assert!(cache.update(f.clone(), false).is_some());
    for i in 2..20 {
        f.id = i;
        assert!(cache.update(f.clone(), false).is_some());
    }
    assert_eq!(cache.frames.len(), apps_wire::MAX_SHARED);
}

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

/// Fit an overhanging menu inside the shared image without changing any
/// guest window geometry. Input uses exactly the inverse paint transform.
#[derive(Clone, Copy)]
pub struct Menu {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    source: (i32, i32),
}

impl Menu {
    pub fn new(client: (i32, i32), origin: (i32, i32), source: (i32, i32)) -> Self {
        let (x, y, w, h) = fit_work_area(origin, source, (0, 0, client.0, client.1));
        Self { x, y, w: w.max(1), h: h.max(1), source }
    }

    pub fn hit(self, x: i32, y: i32) -> Option<(i32, i32)> {
        let (dx, dy) = (x - self.x, y - self.y);
        if !(0..self.w).contains(&dx) || !(0..self.h).contains(&dy) { return None; }
        Some((dx * self.source.0 / self.w, dy * self.source.1 / self.h))
    }

    pub fn paint(self, frame: &mut Frame, bgra: &[u8], stride: usize, crop: (usize, usize)) {
        let (sw, sh) = (self.source.0 as usize, self.source.1 as usize);
        if stride == 0 || crop.0 + sw > stride || crop.1 + sh > bgra.len() / 4 / stride { return; }
        let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
        for row in 0..self.h {
            let start = ((crop.1 + row as usize * sh / self.h as usize) * stride + crop.0) * 4;
            let pixels = &bgra[start..start + sw * 4];
            // PrintWindow can flatten the unused XAML backing rectangle to
            // opaque black. Trim only outside the painted span, keeping text.
            let painted = |p: &[u8]| p[..3] != [0; 3] || (1..255).contains(&p[3]);
            let Some(left) = pixels.chunks_exact(4).position(painted) else { continue };
            let right = pixels.chunks_exact(4).rposition(painted).unwrap() + 1;
            let base = ((self.y + row) as usize * frame.width as usize + self.x as usize) * 3;
            for col in 0..self.w as usize {
                let sx = col * sw / self.w as usize;
                if !(left..right).contains(&sx) { continue; }
                let p = &pixels[sx * 4..][..4];
                if has_alpha && p[3] == 0 { continue; }
                let i = base + col * 3;
                let dst = &mut frame.rgb[i..i+3];
                let rgb = [p[2], p[1], p[0]];
                if !has_alpha || p[3] == 255 {
                    dst.copy_from_slice(&rgb);
                } else {
                    // DWM shadows are premultiplied. Blend with the shared
                    // document, never with pixels from the guest desktop.
                    let inverse = 255 - u16::from(p[3]);
                    for (channel, src) in dst.iter_mut().zip(rgb) {
                        *channel = src.saturating_add(((u16::from(*channel) * inverse + 127) / 255) as u8);
                    }
                }
            }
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
    fn xaml_shadow_blends_and_unused_black_padding_does_not_cover_the_owner() {
        let mut frame = Frame { dpi: 96, id: 1, width: 3, height: 1, rgb: vec![200; 9] };
        let menu = Menu::new((3,1), (0,0), (3,1));
        menu.paint(&mut frame, &[0,0,0,255, 0,0,0,64, 30,40,50,255], 3, (0,0));
        assert_eq!(frame.rgb, [200,200,200,150,150,150,50,40,30]);
    }

    #[test]
    fn overhang_is_visible_and_clicks_map_back_to_the_original_menu() {
        let mut frame = Frame { dpi: 96, id: 1, width: 3, height: 2, rgb: vec![42; 18] };
        let menu = Menu::new((3, 2), (2, 2), (3, 1));
        menu.paint(&mut frame, &[1,2,3,255, 0,0,0,0, 4,5,6,255], 3, (0,0));
        assert_eq!(&frame.rgb[9..], &[3,2,1,42,42,42,6,5,4]);
        assert_eq!(menu.hit(0,1), Some((0,0)));
        assert_eq!(menu.hit(2,1), Some((2,0)));
        assert_eq!(menu.hit(1,0), None);
        menu.paint(&mut frame, &[5,5,5,0, 0,0,0,0, 9,9,9,0], 3, (0,0));
        assert_eq!(&frame.rgb[9..], &[5,5,5,0,0,0,9,9,9]);
        let large = Menu::new((100, 60), (-40, -10), (200,120));
        assert_eq!(large.hit(99,59), Some((198,118)));
        assert_eq!(large.hit(100,60), None);
    }
}
