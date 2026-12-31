//! Fit the controls to the live picture. Only request a native resize once
//! the guest mode, divider and window have all stopped changing.
use super::{widgets, App, Instant, Shell, Tab, UiResult};
use std::time::Duration;
use crate::{
    start::{work_area, SMALLEST},
};
use hextk::GdkRectangle;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Toolbar {
    inset: i32,
    width: i32,
}

impl Toolbar {
    pub(super) fn bounds(self, area: GdkRectangle) -> GdkRectangle {
        if self.width <= 0 || area.width <= 0 {
            return area;
        }
        // Very narrow portrait guests still need seven accessible hit targets.
        let width = self.width.max(360).min(area.width);
        let inset = (self.inset - (width - self.width) / 2).clamp(0, area.width - width);
        GdkRectangle {
            x: area.x + inset,
            width,
            ..area
        }
    }

    pub(super) fn controls(width: i32) -> i32 {
        if width >= 820 {
            (width / 5).clamp(198, 278)
        } else {
            (width / 5).clamp(110, 156)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Geometry {
    outer: (i32, i32),
    slot: (i32, i32),
    guest: Option<(u32, u32)>,
    toolbar: Toolbar,
}

impl Geometry {
    fn fit(self, previous: Option<Self>, limit: (i32, i32)) -> Option<(i32, i32)> {
        let (w, h) = self.guest?;
        let (width, height) = self.slot;
        let (dx, dy) = (self.outer.0 - width, self.outer.1 - height);
        // Tiling compositors may reserve a narrow border without advertising
        // maximized state. Respect that layout, including half-screen tiles.
        const EDGE_GAP: i32 = 24;
        if w == 0
            || h == 0
            || width <= 0
            || height <= 0
            || dx < 0
            || dy < 0
            || self.outer.0 >= limit.0 - EDGE_GAP
            || self.outer.1 >= limit.1 - EDGE_GAP
            || limit.0 < SMALLEST.0
            || limit.1 < SMALLEST.1
        {
            return None;
        }
        // Preserve the axis the user moved. For a resolution or sidebar change
        // preserve panel width and adjust height. Derive from guest pixels,
        // never a rounded frame, so repeated changes cannot accumulate drift.
        let ratio = f64::from(w) / f64::from(h);
        let vertical = previous.is_some_and(|last| {
            last.guest == self.guest
                && f64::from((last.outer.1 - self.outer.1).abs()) * ratio
                    > f64::from((last.outer.0 - self.outer.0).abs())
        });
        let wanted = if vertical {
            f64::from(height) * ratio
        } else {
            f64::from(width)
        };
        let panel = wanted
            .min(f64::from(limit.0 - dx))
            .min(f64::from(limit.1 - dy) * ratio);
        let next = (
            (panel.round() as i32 + dx).max(SMALLEST.0),
            ((panel / ratio).round() as i32 + dy).max(SMALLEST.1),
        );
        ((next.0 - self.outer.0).abs() > 1 || (next.1 - self.outer.1).abs() > 1).then_some(next)
    }
}

impl Shell {
    pub fn tick(&self, app: &App) -> UiResult {
        let window = app.window();
        let outer = window.widget().allocation();
        let slot = app.display().available(self.shown[0].allocation());
        let live = app
            .read(|s| s.tab == Tab::Display && !s.expanded)
            .then(|| app.display().geometry())
            .flatten();
        let toolbar = live
            .map(|(_, frame)| Toolbar {
                inset: frame.x - slot.x,
                width: frame.width,
            })
            .unwrap_or_default();
        let current = Geometry {
            outer: (outer.width, outer.height),
            slot: (slot.width, slot.height),
            guest: live.map(|(size, _)| size),
            toolbar,
        };
        if self.geometry.replace(Some(current)) != Some(current) {
            self.changed.set(Some(Instant::now()));
            self.toolbar.set(toolbar);
            app.render_later();
            return Ok(());
        }
        if !self
            .changed
            .get()
            .is_some_and(|when| when.elapsed() >= Duration::from_millis(200))
        {
            return Ok(());
        }
        self.changed.set(None);
        let previous = self.settled.replace(Some(current));
        if current.guest.is_none()
            || window.is_fullscreen()
            || window.is_maximized()
            || app.is_fullscreen()
        {
            return Ok(());
        }
        let Some(native) = window.native_adapter() else {
            return Ok(());
        };
        let Some(display) = native.get_screen().get_display().native_display() else {
            return Ok(());
        };
        // Wayland toplevel container bounds are owned exclusively by compositor
        // xdg_toplevel.configure events; client-side resize only desynchronizes
        // the buffer geometry from the compositor's window borders.
        if display.is_wayland() {
            return Ok(());
        }
        let (w, h) = work_area(&display);
        if let Some((width, height)) = current.fit(previous, (w as i32, h as i32)) {
            let window = window.clone();
            app.context().spawn_local(async move {
                if let Ok(state) = native.native_window().get_state().await {
                    if state.maximized_horizontally
                        || state.maximized_vertically
                        || state.iconified
                        || state
                            .edge_constraints
                            .is_some_and(|edges| edges & 0x55 != 0)
                    {
                        return;
                    }
                }
                if window.widget().allocation() == outer
                    && !window.is_maximized()
                    && !window.is_fullscreen()
                {
                    if let Err(error) = native.resize(width.into(), height.into()).await {
                        widgets::report(Err(error.into()));
                        return;
                    }
                    // Wayland can resize the surface without sending a configure
                    // back to the client. Never paint a stale, larger widget tree
                    // into the new buffer, or override a competing compositor resize.
                    if let Ok((w, h)) = native.get_size().await {
                        if (w.round() as i32, h.round() as i32) == (width, height)
                            && window.widget().allocation() == outer
                            && !window.is_fullscreen() && !window.is_maximized()
                        {
                            let next = GdkRectangle { width, height, ..outer };
                            widgets::report(window.widget().size_allocate(next).map_err(Into::into));
                            widgets::report(window.widget().queue_draw().map_err(Into::into));
                        }
                    }
                }
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn layout(w: i32, h: i32) -> Geometry {
        Geometry {
            outer: (w + 300, h + 160),
            slot: (w, h),
            guest: Some((1920, 1080)),
            toolbar: Toolbar::default(),
        }
    }

    #[test]
    fn resize_follows_drag_axis_and_stops_at_the_guest_ratio() {
        let limit = (1920, 1080);
        let old = layout(960, 540);
        assert_eq!(old.fit(None, limit), None);
        assert_eq!(layout(1280, 540).fit(Some(old), limit), Some((1580, 880)));
        assert_eq!(layout(960, 720).fit(Some(old), limit), Some((1580, 880)));
        assert_eq!(layout(1280, 720).fit(Some(old), limit), None);
        let mut mode = old;
        mode.guest = Some((800, 600));
        assert_eq!(mode.fit(Some(old), limit), Some((1260, 880)));
        assert_eq!(mode.fit(Some(old), (1260, 840)), None);
        assert_eq!(layout(1290, 672).fit(None, (1600, 840)), None);
        assert_eq!(layout(480, 672).fit(None, (1600, 840)), None);
        mode.guest = None;
        assert_eq!(mode.fit(Some(old), limit), None);
    }

    #[test]
    fn toolbar_matches_the_panel_instead_of_the_window() {
        let area = GdkRectangle {
            x: 205,
            y: 80,
            width: 1060,
            height: 47,
        };
        for (inset, width) in [(34, 991), (160, 740), (320, 420)] {
            let bar = Toolbar { inset, width };
            let fit = bar.bounds(area);
            assert_eq!((fit.x, fit.width), (area.x + inset, width));
            assert!(fit.width - Toolbar::controls(width) > 240);
        }
        assert_eq!(Toolbar::default().bounds(area), area);
    }
}
