// Module: qemu_lightning.opengl.reactos.frame_pipeline
// Purpose: Bounded NT5 frame pipeline policy & fence ring shared by WGL frontend and Win32 WSI.
// Created: 2026-12-25
// Architecture: Pure-Rust policy & tests mirroring reactos_frame_pipeline.hpp.

pub const FRAME_PIPELINE_OFF: u32 = 0;
pub const FRAME_PIPELINE_DEFAULT: u32 = 2;
pub const FRAME_PIPELINE_MAXIMUM: u32 = 4;
pub const FRAME_PIPELINE_IMAGES: u32 = 3;

pub fn parse_frame_pipeline(value: Option<&str>) -> u32 {
    let Some(s) = value else {
        return FRAME_PIPELINE_DEFAULT;
    };
    let bytes = s.as_bytes();
    if bytes.len() != 1 || bytes[0] < b'0' || bytes[0] > b'0' + FRAME_PIPELINE_MAXIMUM as u8 {
        return FRAME_PIPELINE_DEFAULT;
    }
    (bytes[0] - b'0') as u32
}

pub const fn min_swapchain_images(minimum: u32, maximum: u32, bounded: u32, depth: u32) -> u32 {
    if depth == FRAME_PIPELINE_OFF
        || maximum != bounded
        || minimum >= FRAME_PIPELINE_IMAGES
        || maximum < FRAME_PIPELINE_IMAGES
    {
        minimum
    } else {
        FRAME_PIPELINE_IMAGES
    }
}

pub const fn retire_fence(present_worker: bool, depth: u32) -> bool {
    present_worker && depth != FRAME_PIPELINE_OFF
}

pub fn take_retired(retired: &mut bool) -> bool {
    if !*retired {
        return false;
    }
    *retired = false;
    true
}

#[derive(Default)]
pub struct FrameRing<T> {
    fences: [Option<T>; FRAME_PIPELINE_MAXIMUM as usize],
    count: usize,
}

impl<T> FrameRing<T> {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn push(&mut self, fence: T, depth: u32) -> Option<T> {
        let clamped = depth.clamp(1, FRAME_PIPELINE_MAXIMUM) as usize;
        let oldest = if self.count >= clamped {
            let first = self.fences[0].take();
            for i in 1..self.count {
                self.fences[i - 1] = self.fences[i].take();
            }
            self.count -= 1;
            first
        } else {
            None
        };
        self.fences[self.count] = Some(fence);
        self.count += 1;
        oldest
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.count == 0 {
            return None;
        }
        let first = self.fences[0].take();
        for i in 1..self.count {
            self.fences[i - 1] = self.fences[i].take();
        }
        self.count -= 1;
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_pipeline_parsing_images_and_ring_order() {
        assert_eq!(parse_frame_pipeline(None), FRAME_PIPELINE_DEFAULT);
        assert_eq!(parse_frame_pipeline(Some("0")), 0);
        assert_eq!(parse_frame_pipeline(Some("4")), 4);
        assert_eq!(parse_frame_pipeline(Some("5")), FRAME_PIPELINE_DEFAULT);
        assert_eq!(parse_frame_pipeline(Some("10")), FRAME_PIPELINE_DEFAULT);

        assert_eq!(min_swapchain_images(2, 16, 16, 2), 3);
        assert_eq!(min_swapchain_images(2, 16, 16, 0), 2);
        assert_eq!(min_swapchain_images(2, 2, 16, 2), 2);

        let mut retired = true;
        assert!(retire_fence(true, 2));
        assert!(!retire_fence(false, 2));
        assert!(take_retired(&mut retired));
        assert!(!take_retired(&mut retired));

        let mut ring = FrameRing::default();
        assert_eq!(ring.push(10, 2), None);
        assert_eq!(ring.push(20, 2), None);
        assert_eq!(ring.push(30, 2), Some(10));
        assert_eq!(ring.push(40, 2), Some(20));
        assert_eq!(ring.pop(), Some(30));
        assert_eq!(ring.pop(), Some(40));
        assert_eq!(ring.pop(), None);
    }
}
