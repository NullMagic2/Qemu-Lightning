//! Module: lightning.display.gtk_damage
//! Purpose: Bounded GTK queueing, retained repaint, and EGL buffer-age damage planner.
//! Created: 2026-12-25

use crate::types::{
    LIGHTNING_GTK_DAMAGE_MAX_BUFFER_AGE, LIGHTNING_GTK_DAMAGE_MAX_RECTS,
    LIGHTNING_GTK_DAMAGE_UNKNOWN_BUFFER_AGE, LightningGtkDamageLayout, LightningGtkDamagePlan,
    LightningGtkDamageRect, LightningGtkDamageRegion,
};

const MAXIMUM_DIMENSION: u32 = 16_384;
const MAXIMUM_SCALE: u32 = 8;
const HISTORY_CAPACITY: usize = LIGHTNING_GTK_DAMAGE_MAX_BUFFER_AGE as usize - 1;
const FULL_AREA_NUMERATOR: u64 = 3;
const FULL_AREA_DENOMINATOR: u64 = 4;
const SOURCE_GUARD_TEXELS: u32 = 1;
const DEVICE_GUARD_PIXELS: u32 = 1;
const REQUEST_MARKER_EXTENT: u32 = 1;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Box2d {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Box2d {
    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn area(self) -> u64 {
        if self.is_empty() {
            0
        } else {
            (self.x1 - self.x0) as u64 * (self.y1 - self.y0) as u64
        }
    }

    fn contains(self, inner: Self) -> bool {
        self.x0 <= inner.x0 && self.y0 <= inner.y0 && self.x1 >= inner.x1 && self.y1 >= inner.y1
    }

    fn unite(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }
}

fn union_area(boxes: &[Box2d]) -> u64 {
    let mut edges = [0u32; 2 * LIGHTNING_GTK_DAMAGE_MAX_RECTS];
    let mut edge_count = 0usize;
    for b in boxes {
        edges[edge_count] = b.x0;
        edges[edge_count + 1] = b.x1;
        edge_count += 2;
    }
    edges[..edge_count].sort_unstable();

    let mut area = 0u64;
    for e in 0..edge_count.saturating_sub(1) {
        let left = edges[e];
        let right = edges[e + 1];
        if left == right {
            continue;
        }
        let mut spans = [Box2d::default(); LIGHTNING_GTK_DAMAGE_MAX_RECTS];
        let mut span_count = 0usize;
        for &b in boxes {
            if b.x0 <= left && b.x1 >= right && !b.is_empty() {
                spans[span_count] = b;
                span_count += 1;
            }
        }
        spans[..span_count].sort_unstable_by_key(|b| b.y0);

        let mut covered = 0u64;
        let mut run_start = 0u32;
        let mut run_end = 0u32;
        let mut running = false;
        for span in &spans[..span_count] {
            if running && span.y0 <= run_end {
                run_end = run_end.max(span.y1);
                continue;
            }
            if running {
                covered += (run_end - run_start) as u64;
            }
            run_start = span.y0;
            run_end = span.y1;
            running = true;
        }
        if running {
            covered += (run_end - run_start) as u64;
        }
        area += covered * (right - left) as u64;
    }
    area
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Added {
    Unchanged,
    Stored(Box2d),
    Full,
}

#[derive(Clone, Copy, Default)]
struct Region {
    boxes: [Box2d; LIGHTNING_GTK_DAMAGE_MAX_RECTS],
    count: usize,
    full: bool,
}

impl Region {
    fn clear(&mut self) {
        self.count = 0;
        self.full = false;
    }

    fn set_full(&mut self) {
        self.count = 0;
        self.full = true;
    }

    fn is_empty(&self) -> bool {
        !self.full && self.count == 0
    }

    fn covers(&self, b: Box2d) -> bool {
        if self.full || b.is_empty() {
            return true;
        }
        self.boxes[..self.count].iter().any(|outer| outer.contains(b))
    }

    fn area(&self) -> u64 {
        union_area(&self.boxes[..self.count])
    }

    fn remove(&mut self, index: usize) {
        self.count -= 1;
        self.boxes[index] = self.boxes[self.count];
    }

    fn absorb(&mut self, b: Box2d) {
        let mut i = 0;
        while i < self.count {
            if b.contains(self.boxes[i]) {
                self.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn add(&mut self, b: Box2d, widget_area: u64) -> Added {
        if self.covers(b) {
            return Added::Unchanged;
        }
        let mut grown = b;
        if self.count == LIGHTNING_GTK_DAMAGE_MAX_RECTS {
            let mut best = 0usize;
            let mut best_growth = u64::MAX;
            for i in 0..self.count {
                let growth = self.boxes[i].unite(b).area() - self.boxes[i].area();
                if growth < best_growth {
                    best = i;
                    best_growth = growth;
                }
            }
            grown = self.boxes[best].unite(b);
            self.remove(best);
        }
        self.absorb(grown);
        self.boxes[self.count] = grown;
        self.count += 1;

        let bound: u64 = self.boxes[..self.count].iter().map(|r| r.area()).sum();
        if bound * FULL_AREA_DENOMINATOR >= widget_area * FULL_AREA_NUMERATOR
            && self.area() * FULL_AREA_DENOMINATOR >= widget_area * FULL_AREA_NUMERATOR
        {
            self.set_full();
            return Added::Full;
        }
        Added::Stored(grown)
    }
}

fn framebuffer_width(layout: &LightningGtkDamageLayout) -> u32 {
    layout.widget_width * layout.device_scale
}

fn framebuffer_height(layout: &LightningGtkDamageLayout) -> u32 {
    layout.widget_height * layout.device_scale
}

fn widget_area(layout: &LightningGtkDamageLayout) -> u64 {
    layout.widget_width as u64 * layout.widget_height as u64
}

fn layout_valid(layout: &LightningGtkDamageLayout) -> bool {
    if layout.source_width == 0
        || layout.source_height == 0
        || layout.source_width > MAXIMUM_DIMENSION
        || layout.source_height > MAXIMUM_DIMENSION
        || layout.widget_width == 0
        || layout.widget_height == 0
        || layout.widget_width > MAXIMUM_DIMENSION
        || layout.widget_height > MAXIMUM_DIMENSION
        || layout.device_scale == 0
        || layout.device_scale > MAXIMUM_SCALE
        || layout.dest_width == 0
        || layout.dest_height == 0
    {
        return false;
    }
    layout.dest_x as u64 + layout.dest_width as u64 <= framebuffer_width(layout) as u64
        && layout.dest_y as u64 + layout.dest_height as u64 <= framebuffer_height(layout) as u64
}

fn scale_down(value: u64, span: u64, extent: u64) -> u32 {
    (value * span / extent) as u32
}

fn scale_up(value: u64, span: u64, extent: u64) -> u32 {
    (value * span).div_ceil(extent) as u32
}

fn logical_from_device(
    layout: &LightningGtkDamageLayout,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
) -> Box2d {
    let s = layout.device_scale;
    Box2d {
        x0: x0 / s,
        y0: y0 / s,
        x1: layout.widget_width.min(x1.div_ceil(s)),
        y1: layout.widget_height.min(y1.div_ceil(s)),
    }
}

fn source_to_logical(
    layout: &LightningGtkDamageLayout,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Box2d {
    let sx0 = x.saturating_sub(SOURCE_GUARD_TEXELS);
    let sy0 = y.saturating_sub(SOURCE_GUARD_TEXELS);
    let sx1 = layout.source_width.min(x + width + SOURCE_GUARD_TEXELS);
    let sy1 = layout.source_height.min(y + height + SOURCE_GUARD_TEXELS);
    let left =
        layout.dest_x + scale_down(sx0 as u64, layout.dest_width as u64, layout.source_width as u64);
    let right =
        layout.dest_x + scale_up(sx1 as u64, layout.dest_width as u64, layout.source_width as u64);
    let top = layout.dest_y
        + scale_down(sy0 as u64, layout.dest_height as u64, layout.source_height as u64);
    let bottom = layout.dest_y
        + scale_up(sy1 as u64, layout.dest_height as u64, layout.source_height as u64);
    let x0 = left.saturating_sub(DEVICE_GUARD_PIXELS);
    let y0 = top.saturating_sub(DEVICE_GUARD_PIXELS);
    let x1 = framebuffer_width(layout).min(right + DEVICE_GUARD_PIXELS);
    let y1 = framebuffer_height(layout).min(bottom + DEVICE_GUARD_PIXELS);
    logical_from_device(layout, x0, y0, x1, y1)
}

fn framebuffer_rect_valid(
    layout: &LightningGtkDamageLayout,
    rect: LightningGtkDamageRect,
) -> bool {
    rect.width > 0
        && rect.height > 0
        && rect.x as u64 + rect.width as u64 <= framebuffer_width(layout) as u64
        && rect.y as u64 + rect.height as u64 <= framebuffer_height(layout) as u64
}

fn framebuffer_to_logical(
    layout: &LightningGtkDamageLayout,
    rect: LightningGtkDamageRect,
) -> Box2d {
    let top = framebuffer_height(layout) - (rect.y + rect.height);
    logical_from_device(layout, rect.x, top, rect.x + rect.width, top + rect.height)
}

fn logical_to_framebuffer(layout: &LightningGtkDamageLayout, b: Box2d) -> LightningGtkDamageRect {
    let s = layout.device_scale;
    LightningGtkDamageRect {
        x: b.x0 * s,
        y: (layout.widget_height - b.y1) * s,
        width: (b.x1 - b.x0) * s,
        height: (b.y1 - b.y0) * s,
    }
}

fn export_logical(region: &Region) -> LightningGtkDamageRegion {
    let mut output = LightningGtkDamageRegion {
        full: region.full,
        ..LightningGtkDamageRegion::default()
    };
    if !output.full {
        for &b in &region.boxes[..region.count] {
            output.rects[output.count as usize] = LightningGtkDamageRect {
                x: b.x0,
                y: b.y0,
                width: b.x1 - b.x0,
                height: b.y1 - b.y0,
            };
            output.count += 1;
        }
    }
    output
}

fn export_framebuffer(
    layout: &LightningGtkDamageLayout,
    region: &Region,
) -> LightningGtkDamageRegion {
    let mut output = LightningGtkDamageRegion {
        full: region.full,
        ..LightningGtkDamageRegion::default()
    };
    if !output.full {
        for &b in &region.boxes[..region.count] {
            output.rects[output.count as usize] = logical_to_framebuffer(layout, b);
            output.count += 1;
        }
    }
    output
}

fn device_area(layout: &LightningGtkDamageLayout, region: &Region) -> u64 {
    if region.full {
        framebuffer_width(layout) as u64 * framebuffer_height(layout) as u64
    } else {
        let scale_area = layout.device_scale as u64 * layout.device_scale as u64;
        region.area() * scale_area
    }
}

fn set_queue_full(queue: &mut LightningGtkDamageRegion) {
    *queue = LightningGtkDamageRegion {
        full: true,
        ..LightningGtkDamageRegion::default()
    };
}

fn append_queue(queue: &mut LightningGtkDamageRegion, b: Box2d) {
    if queue.full {
        return;
    }
    if queue.count as usize == LIGHTNING_GTK_DAMAGE_MAX_RECTS {
        set_queue_full(queue);
        return;
    }
    queue.rects[queue.count as usize] = LightningGtkDamageRect {
        x: b.x0,
        y: b.y0,
        width: b.x1 - b.x0,
        height: b.y1 - b.y0,
    };
    queue.count += 1;
}

pub struct LightningGtkDamage {
    committed: LightningGtkDamageLayout,
    draw_layout: LightningGtkDamageLayout,
    pending: Region,
    draw_swap: Region,
    history: [Region; HISTORY_CAPACITY],
    history_count: u32,
    requested: bool,
    full_queued: bool,
    in_draw: bool,
}

impl Default for LightningGtkDamage {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningGtkDamage {
    pub fn new() -> Self {
        let mut owner = Self {
            committed: LightningGtkDamageLayout::default(),
            draw_layout: LightningGtkDamageLayout::default(),
            pending: Region::default(),
            draw_swap: Region::default(),
            history: [Region::default(); HISTORY_CAPACITY],
            history_count: 0,
            requested: false,
            full_queued: false,
            in_draw: false,
        };
        owner.reset_retained();
        owner
    }

    fn reset_retained(&mut self) {
        for older in &mut self.history {
            older.clear();
        }
        self.history_count = 0;
        self.pending.set_full();
        self.in_draw = false;
    }

    pub fn invalidate(&mut self) {
        self.reset_retained();
        self.full_queued = false;
    }

    pub fn queue_full(&mut self) {
        self.reset_retained();
        self.full_queued = true;
        self.requested = true;
    }

    fn begin_queue(
        &mut self,
        layout: &LightningGtkDamageLayout,
        queue: &mut LightningGtkDamageRegion,
    ) -> bool {
        *queue = LightningGtkDamageRegion::default();
        self.requested = true;
        if self.pending.full || self.committed != *layout {
            self.pending.set_full();
            if !self.full_queued {
                self.full_queued = true;
                set_queue_full(queue);
            }
            return false;
        }
        true
    }

    fn queue_box(
        &mut self,
        layout: &LightningGtkDamageLayout,
        b: Box2d,
        queue: &mut LightningGtkDamageRegion,
    ) {
        match self.pending.add(b, widget_area(layout)) {
            Added::Unchanged => {}
            Added::Stored(stored) => append_queue(queue, stored),
            Added::Full => {
                self.full_queued = true;
                set_queue_full(queue);
            }
        }
    }

    pub fn add_source(
        &mut self,
        layout: &LightningGtkDamageLayout,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        queue: &mut LightningGtkDamageRegion,
    ) -> bool {
        if !layout_valid(layout)
            || x as u64 + width as u64 > layout.source_width as u64
            || y as u64 + height as u64 > layout.source_height as u64
        {
            self.queue_full();
            set_queue_full(queue);
            return false;
        }
        *queue = LightningGtkDamageRegion::default();
        if width == 0 || height == 0 {
            return true;
        }
        if self.begin_queue(layout, queue) {
            self.queue_box(layout, source_to_logical(layout, x, y, width, height), queue);
        }
        true
    }

    pub fn add_framebuffer(
        &mut self,
        layout: &LightningGtkDamageLayout,
        rects: &[LightningGtkDamageRect],
        queue: &mut LightningGtkDamageRegion,
    ) -> bool {
        if !layout_valid(layout) || rects.len() > LIGHTNING_GTK_DAMAGE_MAX_RECTS {
            self.queue_full();
            set_queue_full(queue);
            return false;
        }
        for &rect in rects {
            if !framebuffer_rect_valid(layout, rect) {
                self.queue_full();
                set_queue_full(queue);
                return false;
            }
        }
        if self.begin_queue(layout, queue) {
            for &rect in rects {
                if queue.full {
                    break;
                }
                self.queue_box(layout, framebuffer_to_logical(layout, rect), queue);
            }
        }
        true
    }

    pub fn request(
        &mut self,
        layout: &LightningGtkDamageLayout,
        queue: &mut LightningGtkDamageRegion,
    ) -> bool {
        if !layout_valid(layout) {
            self.queue_full();
            set_queue_full(queue);
            return false;
        }
        if self.begin_queue(layout, queue) && self.pending.is_empty() {
            let x = layout.dest_x / layout.device_scale;
            let y = layout.dest_y / layout.device_scale;
            let marker = Box2d {
                x0: x,
                y0: y,
                x1: layout.widget_width.min(x + REQUEST_MARKER_EXTENT),
                y1: layout.widget_height.min(y + REQUEST_MARKER_EXTENT),
            };
            self.queue_box(layout, marker, queue);
        }
        true
    }

    pub fn plan(
        &mut self,
        layout: &LightningGtkDamageLayout,
        buffer_age: u32,
        render_rects: &[LightningGtkDamageRect],
        plan: &mut LightningGtkDamagePlan,
    ) -> bool {
        *plan = LightningGtkDamagePlan::default();
        if !layout_valid(layout) || render_rects.len() > LIGHTNING_GTK_DAMAGE_MAX_RECTS {
            self.invalidate();
            return false;
        }

        let full = self.pending.full || self.committed != *layout;
        let mut late = Region::default();
        plan.draw = self.requested || full || !self.pending.is_empty();
        plan.buffer_age = buffer_age;
        plan.framebuffer_pixels =
            framebuffer_width(layout) as u64 * framebuffer_height(layout) as u64;
        if !plan.draw {
            self.in_draw = false;
            return true;
        }

        self.draw_swap = self.pending;
        if full {
            self.draw_swap.set_full();
        }
        plan.queued_pixels = if self.full_queued {
            plan.framebuffer_pixels
        } else {
            device_area(layout, &self.pending)
        };

        for &rect in render_rects {
            if self.draw_swap.full {
                break;
            }
            if !framebuffer_rect_valid(layout, rect) {
                self.draw_swap.set_full();
                break;
            }
            let b = framebuffer_to_logical(layout, rect);
            if !self.draw_swap.covers(b) {
                let area = widget_area(layout);
                self.draw_swap.add(b, area);
                late.add(b, area);
            }
        }
        if self.draw_swap.full && !self.full_queued {
            late.set_full();
        }

        let mut repaint = self.draw_swap;
        let age_known = buffer_age != LIGHTNING_GTK_DAMAGE_UNKNOWN_BUFFER_AGE
            && buffer_age <= LIGHTNING_GTK_DAMAGE_MAX_BUFFER_AGE
            && buffer_age - 1 <= self.history_count;
        if !age_known {
            repaint.set_full();
        } else {
            let area = widget_area(layout);
            for i in 0..(buffer_age - 1) as usize {
                if repaint.full {
                    break;
                }
                let older = self.history[i];
                if older.full {
                    repaint.set_full();
                    break;
                }
                for &b in &older.boxes[..older.count] {
                    if repaint.full {
                        break;
                    }
                    repaint.add(b, area);
                }
            }
        }

        plan.repaint = export_framebuffer(layout, &repaint);
        plan.swap = export_framebuffer(layout, &self.draw_swap);
        plan.late_queue = export_logical(&late);
        plan.repaint_pixels = device_area(layout, &repaint);
        plan.swap_pixels = device_area(layout, &self.draw_swap);
        self.draw_layout = *layout;
        self.in_draw = true;
        true
    }

    pub fn commit(&mut self, success: bool) {
        if !self.in_draw {
            return;
        }
        self.in_draw = false;
        if !success {
            self.invalidate();
            return;
        }
        for i in (1..HISTORY_CAPACITY).rev() {
            self.history[i] = self.history[i - 1];
        }
        self.history[0] = self.draw_swap;
        self.history_count = (self.history_count + 1).min(HISTORY_CAPACITY as u32);
        self.committed = self.draw_layout;
        self.pending.clear();
        self.requested = false;
        self.full_queued = false;
    }
}

fn reject_ffi(owner: *mut LightningGtkDamage, queue: *mut LightningGtkDamageRegion) -> bool {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.queue_full();
    }
    if let Some(queue) = unsafe { queue.as_mut() } {
        set_queue_full(queue);
    }
    false
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_gtk_damage_new() -> *mut LightningGtkDamage {
    Box::into_raw(Box::new(LightningGtkDamage::new()))
}

/// # Safety
/// `owner` must be null or returned by `lightning_gtk_damage_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_free(owner: *mut LightningGtkDamage) {
    if !owner.is_null() {
        unsafe { drop(Box::from_raw(owner)) };
    }
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_invalidate(owner: *mut LightningGtkDamage) {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.invalidate();
    }
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_queue_full(owner: *mut LightningGtkDamage) {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.queue_full();
    }
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_add_source(
    owner: *mut LightningGtkDamage,
    layout: *const LightningGtkDamageLayout,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    queue: *mut LightningGtkDamageRegion,
) -> bool {
    let (Some(o), Some(l), Some(q)) = (
        unsafe { owner.as_mut() },
        unsafe { layout.as_ref() },
        unsafe { queue.as_mut() },
    ) else {
        return reject_ffi(owner, queue);
    };
    o.add_source(l, x, y, width, height, q)
}

/// # Safety
/// Pointer arguments must be null or valid; `rects` must be readable for `count` items if `count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_add_framebuffer(
    owner: *mut LightningGtkDamage,
    layout: *const LightningGtkDamageLayout,
    rects: *const LightningGtkDamageRect,
    count: u32,
    queue: *mut LightningGtkDamageRegion,
) -> bool {
    let (Some(o), Some(l), Some(q)) = (
        unsafe { owner.as_mut() },
        unsafe { layout.as_ref() },
        unsafe { queue.as_mut() },
    ) else {
        return reject_ffi(owner, queue);
    };
    if count as usize > LIGHTNING_GTK_DAMAGE_MAX_RECTS || (count != 0 && rects.is_null()) {
        return reject_ffi(owner, queue);
    }
    let slice = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(rects, count as usize) }
    };
    o.add_framebuffer(l, slice, q)
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_request(
    owner: *mut LightningGtkDamage,
    layout: *const LightningGtkDamageLayout,
    queue: *mut LightningGtkDamageRegion,
) -> bool {
    let (Some(o), Some(l), Some(q)) = (
        unsafe { owner.as_mut() },
        unsafe { layout.as_ref() },
        unsafe { queue.as_mut() },
    ) else {
        return reject_ffi(owner, queue);
    };
    o.request(l, q)
}

/// # Safety
/// Pointer arguments must be null or valid; `render_rects` must be readable for `render_count` items.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_plan(
    owner: *mut LightningGtkDamage,
    layout: *const LightningGtkDamageLayout,
    buffer_age: u32,
    render_rects: *const LightningGtkDamageRect,
    render_count: u32,
    plan: *mut LightningGtkDamagePlan,
) -> bool {
    if let Some(p) = unsafe { plan.as_mut() } {
        *p = LightningGtkDamagePlan::default();
    }
    let (Some(o), Some(l), Some(p)) = (
        unsafe { owner.as_mut() },
        unsafe { layout.as_ref() },
        unsafe { plan.as_mut() },
    ) else {
        if let Some(o) = unsafe { owner.as_mut() } {
            o.invalidate();
        }
        return false;
    };
    if render_count as usize > LIGHTNING_GTK_DAMAGE_MAX_RECTS
        || (render_count != 0 && render_rects.is_null())
    {
        o.invalidate();
        return false;
    }
    let slice = if render_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(render_rects, render_count as usize) }
    };
    o.plan(l, buffer_age, slice, p)
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gtk_damage_commit(
    owner: *mut LightningGtkDamage,
    success: bool,
) {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.commit(success);
    }
}
