//! Module: lightning.display.gdi_damage
//! Purpose: Bounded exact disjoint GDI damage region and 3-slot rotating publication history.
//! Created: 2026-12-25

use crate::gdi_protocol::validate_clip_batch;
use crate::types::{
    LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_MAX_RECTS, LightningDisplayRect, LightningGdiFrame,
};

const PIECE_CAPACITY: usize = 4 * LIGHTNING_GDI_MAX_RECTS;

pub fn overlap_area(a: LightningDisplayRect, b: LightningDisplayRect) -> u64 {
    let left = a.x.max(b.x) as u64;
    let top = a.y.max(b.y) as u64;
    let right = (a.x as u64 + a.width as u64).min(b.x as u64 + b.width as u64);
    let bottom = (a.y as u64 + a.height as u64).min(b.y as u64 + b.height as u64);
    if right > left && bottom > top {
        (right - left) * (bottom - top)
    } else {
        0
    }
}

/// True only when every pixel written by `earlier` is also written by `later`.
pub fn batch_covers(
    width: u32,
    height: u32,
    later: LightningDisplayRect,
    later_clips: &[LightningDisplayRect],
    earlier: LightningDisplayRect,
    earlier_clips: &[LightningDisplayRect],
) -> bool {
    if !validate_clip_batch(width, height, later, later_clips)
        || !validate_clip_batch(width, height, earlier, earlier_clips)
    {
        return false;
    }
    let earlier_iter = if earlier_clips.is_empty() {
        core::slice::from_ref(&earlier)
    } else {
        earlier_clips
    };
    let later_iter = if later_clips.is_empty() {
        core::slice::from_ref(&later)
    } else {
        later_clips
    };
    for &target in earlier_iter {
        let covered: u64 = later_iter
            .iter()
            .map(|&other| overlap_area(target, other))
            .sum();
        if covered != target.width as u64 * target.height as u64 {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug)]
pub struct DamageRegion {
    width: u32,
    height: u32,
    count: usize,
    rectangles: [LightningDisplayRect; LIGHTNING_GDI_MAX_RECTS],
}

impl Default for DamageRegion {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            count: 0,
            rectangles: [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS],
        }
    }
}

impl DamageRegion {
    fn area(r: LightningDisplayRect) -> u64 {
        r.width as u64 * r.height as u64
    }

    fn overlap(a: LightningDisplayRect, b: LightningDisplayRect) -> bool {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }

    fn bounds(a: LightningDisplayRect, b: LightningDisplayRect) -> LightningDisplayRect {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        LightningDisplayRect {
            x,
            y,
            width: (a.x + a.width).max(b.x + b.width) - x,
            height: (a.y + a.height).max(b.y + b.height) - y,
        }
    }

    fn valid(&self, r: LightningDisplayRect) -> bool {
        self.width != 0
            && self.height != 0
            && r.width != 0
            && r.height != 0
            && r.x < self.width
            && r.y < self.height
            && r.width <= self.width - r.x
            && r.height <= self.height - r.y
    }

    fn subtract(
        piece: LightningDisplayRect,
        stored: LightningDisplayRect,
        output: &mut [LightningDisplayRect; PIECE_CAPACITY],
        count: &mut usize,
    ) -> bool {
        let mut append = |r: LightningDisplayRect| -> bool {
            if r.width == 0 || r.height == 0 {
                return true;
            }
            if *count == PIECE_CAPACITY {
                return false;
            }
            output[*count] = r;
            *count += 1;
            true
        };
        if !Self::overlap(piece, stored) {
            return append(piece);
        }
        let right = piece.x + piece.width;
        let bottom = piece.y + piece.height;
        let stored_right = stored.x + stored.width;
        let stored_bottom = stored.y + stored.height;
        let top = piece.y.max(stored.y);
        let low = bottom.min(stored_bottom);
        let left_mid = piece.x.max(stored.x);
        let right_mid = right.min(stored_right);
        append(LightningDisplayRect {
            x: piece.x,
            y: piece.y,
            width: piece.width,
            height: top - piece.y,
        }) && append(LightningDisplayRect {
            x: piece.x,
            y: low,
            width: piece.width,
            height: bottom - low,
        }) && append(LightningDisplayRect {
            x: piece.x,
            y: top,
            width: left_mid - piece.x,
            height: low - top,
        }) && append(LightningDisplayRect {
            x: right_mid,
            y: top,
            width: right - right_mid,
            height: low - top,
        })
    }

    fn remove(&mut self, index: usize) {
        for i in (index + 1)..self.count {
            self.rectangles[i - 1] = self.rectangles[i];
        }
        self.count -= 1;
        self.rectangles[self.count] = LightningDisplayRect::default();
    }

    fn absorb(&mut self, mut rectangle: LightningDisplayRect) -> LightningDisplayRect {
        let mut index = 0;
        while index < self.count {
            if Self::overlap(rectangle, self.rectangles[index]) {
                rectangle = Self::bounds(rectangle, self.rectangles[index]);
                self.remove(index);
                index = 0;
            } else {
                index += 1;
            }
        }
        rectangle
    }

    fn insert_conservative(&mut self, mut rectangle: LightningDisplayRect) {
        rectangle = self.absorb(rectangle);
        if self.count == LIGHTNING_GDI_MAX_RECTS {
            for &r in &self.rectangles[..self.count] {
                rectangle = Self::bounds(rectangle, r);
            }
            self.clear();
        }
        self.rectangles[self.count] = rectangle;
        self.count += 1;
    }

    fn insert(&mut self, mut piece: LightningDisplayRect) {
        loop {
            let mut merged = false;
            for i in 0..self.count {
                let stored = self.rectangles[i];
                let horiz = stored.y == piece.y
                    && stored.height == piece.height
                    && (stored.x + stored.width == piece.x || piece.x + piece.width == stored.x);
                let vert = stored.x == piece.x
                    && stored.width == piece.width
                    && (stored.y + stored.height == piece.y || piece.y + piece.height == stored.y);
                if horiz || vert {
                    piece = Self::bounds(piece, stored);
                    self.remove(i);
                    merged = true;
                    break;
                }
            }
            if !merged {
                break;
            }
        }
        if self.count == LIGHTNING_GDI_MAX_RECTS {
            let mut best = 0usize;
            let mut waste = u64::MAX;
            for i in 0..self.count {
                let b = Self::bounds(piece, self.rectangles[i]);
                let added = Self::area(b) - Self::area(piece) - Self::area(self.rectangles[i]);
                if added < waste {
                    waste = added;
                    best = i;
                }
            }
            let b = Self::bounds(piece, self.rectangles[best]);
            self.remove(best);
            piece = self.absorb(b);
        }
        self.rectangles[self.count] = piece;
        self.count += 1;
    }

    pub fn configure(&mut self, width: u32, height: u32) -> bool {
        if width == 0
            || height == 0
            || width > LIGHTNING_GDI_MAX_DIMENSION
            || height > LIGHTNING_GDI_MAX_DIMENSION
        {
            return false;
        }
        self.width = width;
        self.height = height;
        self.clear();
        true
    }

    pub fn clear(&mut self) {
        self.count = 0;
        self.rectangles = [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS];
    }

    pub fn add(&mut self, rectangle: LightningDisplayRect) -> bool {
        if !self.valid(rectangle) {
            return false;
        }
        let mut buf0 = [LightningDisplayRect::default(); PIECE_CAPACITY];
        let mut buf1 = [LightningDisplayRect::default(); PIECE_CAPACITY];
        let mut use_buf0 = true;
        let mut piece_count = 1usize;
        buf0[0] = rectangle;

        for i in 0..self.count {
            if piece_count == 0 {
                break;
            }
            let stored = self.rectangles[i];
            let mut next_count = 0usize;
            let (pieces, next) = if use_buf0 {
                (&buf0, &mut buf1)
            } else {
                (&buf1, &mut buf0)
            };
            for &piece in &pieces[..piece_count] {
                if !Self::subtract(piece, stored, next, &mut next_count) {
                    self.insert_conservative(rectangle);
                    return true;
                }
            }
            use_buf0 = !use_buf0;
            piece_count = next_count;
        }

        let pieces = if use_buf0 { &buf0 } else { &buf1 };
        for i in 0..piece_count {
            if self.count == LIGHTNING_GDI_MAX_RECTS && i + 1 < piece_count {
                let mut b = pieces[i];
                for &rest in &pieces[(i + 1)..piece_count] {
                    b = Self::bounds(b, rest);
                }
                let absorbed = self.absorb(b);
                self.insert(absorbed);
                break;
            }
            self.insert(pieces[i]);
        }
        true
    }

    pub fn add_batch(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
    ) -> bool {
        if !validate_clip_batch(self.width, self.height, destination, clips) {
            return false;
        }
        let mut candidate = *self;
        let slice = if clips.is_empty() {
            core::slice::from_ref(&destination)
        } else {
            clips
        };
        for &r in slice {
            if !candidate.add(r) {
                return false;
            }
        }
        *self = candidate;
        true
    }

    pub fn unite(&mut self, other: &Self) -> bool {
        if self.width != other.width || self.height != other.height {
            return false;
        }
        let mut candidate = *self;
        for &r in &other.rectangles[..other.count] {
            if !candidate.add(r) {
                return false;
            }
        }
        *self = candidate;
        true
    }

    pub fn import_frame(&mut self, frame: &LightningGdiFrame) -> bool {
        let mut candidate = Self::default();
        if !candidate.configure(frame.width, frame.height)
            || frame.damage_count as usize > LIGHTNING_GDI_MAX_RECTS
        {
            return false;
        }
        if frame.damage_count == 0 {
            if !candidate.add(frame.damage) {
                return false;
            }
        } else {
            for &r in &frame.damage_rects[..frame.damage_count as usize] {
                if !candidate.add(r) {
                    return false;
                }
            }
            if candidate.bounding_box() != frame.damage {
                return false;
            }
        }
        *self = candidate;
        true
    }

    pub fn export_frame(&self, frame: &mut LightningGdiFrame) {
        frame.damage = self.bounding_box();
        frame.damage_count = self.count as u32;
        frame.damage_rects = [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS];
        frame.damage_rects[..self.count].copy_from_slice(&self.rectangles[..self.count]);
    }

    pub fn bounding_box(&self) -> LightningDisplayRect {
        if self.count == 0 {
            return LightningDisplayRect::default();
        }
        self.rectangles[1..self.count]
            .iter()
            .copied()
            .fold(self.rectangles[0], Self::bounds)
    }

    pub fn pixels(&self) -> u64 {
        self.rectangles[..self.count]
            .iter()
            .map(|&r| Self::area(r))
            .sum()
    }

    pub fn full(&self) -> bool {
        self.count == 1
            && self.rectangles[0]
                == LightningDisplayRect {
                    x: 0,
                    y: 0,
                    width: self.width,
                    height: self.height,
                }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn slices(&self) -> &[LightningDisplayRect] {
        &self.rectangles[..self.count]
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PublicationKey {
    pub mode: u32,
    pub epoch: u32,
    pub width: u32,
    pub height: u32,
}

impl PublicationKey {
    pub fn from_frame(frame: &LightningGdiFrame) -> Self {
        Self {
            mode: frame.mode_generation,
            epoch: frame.epoch,
            width: frame.width,
            height: frame.height,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PublicationCopyPlan {
    pub damage: DamageRegion,
    pub observed_damage: DamageRegion,
    pub key: PublicationKey,
    pub generation: u64,
    pub slot: usize,
    pub revision: u32,
    pub full: bool,
}

#[derive(Clone, Copy, Default)]
struct Baseline {
    deficit: DamageRegion,
    key: PublicationKey,
    generation: u64,
    revision: u32,
    valid: bool,
}

pub const PUBLICATION_SLOTS: usize = 3;

pub struct PublicationHistory {
    baselines: [Baseline; PUBLICATION_SLOTS],
    key: PublicationKey,
    pending_plan: PublicationCopyPlan,
    generation: u64,
    observed_revision: u32,
    pending: bool,
    poisoned: bool,
}

impl Default for PublicationHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl PublicationHistory {
    pub fn new() -> Self {
        Self {
            baselines: [Baseline::default(); PUBLICATION_SLOTS],
            key: PublicationKey::default(),
            pending_plan: PublicationCopyPlan::default(),
            generation: 1,
            observed_revision: 0,
            pending: false,
            poisoned: false,
        }
    }

    pub fn plan(&self, slot: usize, frame: &LightningGdiFrame) -> Option<PublicationCopyPlan> {
        if self.poisoned
            || self.pending
            || slot >= PUBLICATION_SLOTS
            || frame.mode_generation == 0
            || frame.epoch == 0
            || frame.revision == 0
        {
            return None;
        }
        let mut observed_damage = DamageRegion::default();
        if !observed_damage.import_frame(frame) || observed_damage.is_empty() {
            return None;
        }
        let key = PublicationKey::from_frame(frame);
        let same_mode = self.key == key;
        if same_mode && frame.revision < self.observed_revision {
            return None;
        }
        let baseline = &self.baselines[slot];
        let mut full = !same_mode
            || !baseline.valid
            || baseline.generation != self.generation
            || baseline.key != key;
        let mut damage = DamageRegion::default();
        if !damage.configure(frame.width, frame.height) {
            return None;
        }
        if full {
            if !damage.add(LightningDisplayRect {
                x: 0,
                y: 0,
                width: frame.width,
                height: frame.height,
            }) {
                return None;
            }
        } else {
            damage = baseline.deficit;
            if !damage.unite(&observed_damage) {
                return None;
            }
            full = damage.full();
        }
        Some(PublicationCopyPlan {
            damage,
            observed_damage,
            key,
            generation: self.generation,
            slot,
            revision: frame.revision,
            full,
        })
    }

    pub fn accepted(&mut self, plan: &PublicationCopyPlan) -> bool {
        if self.poisoned
            || self.pending
            || plan.slot >= PUBLICATION_SLOTS
            || plan.generation != self.generation
            || plan.damage.is_empty()
        {
            return false;
        }
        let mode_changed = self.key != plan.key;
        if !mode_changed && plan.revision < self.observed_revision {
            return false;
        }
        let mut candidate = self.baselines;
        if mode_changed {
            for b in &mut candidate {
                b.valid = false;
                if !b.deficit.configure(plan.key.width, plan.key.height) {
                    return false;
                }
            }
        }
        for b in &mut candidate {
            if !b.deficit.unite(&plan.observed_damage) {
                return false;
            }
        }
        self.baselines = candidate;
        self.key = plan.key;
        self.observed_revision = plan.revision;
        self.pending_plan = *plan;
        self.pending = true;
        true
    }

    pub fn complete(&mut self, slot: usize) -> bool {
        if !self.pending || slot != self.pending_plan.slot {
            return false;
        }
        let baseline = &mut self.baselines[slot];
        baseline.valid = !self.poisoned
            && self.pending_plan.generation == self.generation
            && self.key == self.pending_plan.key;
        if baseline.valid {
            baseline.key = self.pending_plan.key;
            baseline.generation = self.generation;
            baseline.revision = self.pending_plan.revision;
            baseline.deficit.clear();
        }
        self.pending = false;
        self.pending_plan = PublicationCopyPlan::default();
        true
    }

    pub fn choose(
        &self,
        free: [bool; PUBLICATION_SLOTS],
        start: usize,
        frame: &LightningGdiFrame,
    ) -> Option<(PublicationCopyPlan, usize)> {
        let mut best: Option<(PublicationCopyPlan, usize)> = None;
        for turn in 0..PUBLICATION_SLOTS {
            let index = (start + turn) % PUBLICATION_SLOTS;
            if !free[index] {
                continue;
            }
            let candidate = self.plan(index, frame)?;
            let better = match &best {
                None => true,
                Some((prev, _)) => candidate.damage.pixels() < prev.damage.pixels(),
            };
            if better {
                best = Some((candidate, index));
            }
        }
        best
    }

    pub fn invalidate_slot(&mut self, slot: usize) {
        if slot < PUBLICATION_SLOTS {
            self.baselines[slot].valid = false;
        }
    }

    pub fn cancel(&mut self) -> bool {
        if self.generation == u64::MAX {
            self.poisoned = true;
            return false;
        }
        self.generation += 1;
        self.key = PublicationKey::default();
        self.observed_revision = 0;
        self.baselines = [Baseline::default(); PUBLICATION_SLOTS];
        true
    }

    #[allow(dead_code)]
    pub fn valid(&self, slot: usize) -> bool {
        slot < PUBLICATION_SLOTS && self.baselines[slot].valid
    }

    #[allow(dead_code)]
    pub fn revision(&self, slot: usize) -> u32 {
        if slot < PUBLICATION_SLOTS {
            self.baselines[slot].revision
        } else {
            0
        }
    }

    #[allow(dead_code)]
    pub fn pending(&self) -> bool {
        self.pending
    }
}
