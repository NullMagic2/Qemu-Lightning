//! Module: lightning.display.cursor_policy
//! Purpose: Bounded exact-shape, viewport/canvas axis mapping, and overlay geometry.
//! Created: 2026-12-25

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorFormat {
    Monochrome,
    Color,
    MaskedColor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CursorLayout {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub format: CursorFormat,
}

/// Rejects background-XOR shapes that a straight ARGB console cursor cannot represent.
pub fn exact_shape(layout: CursorLayout, maximum_dimension: u32, source: &[u8]) -> bool {
    if layout.width == 0
        || layout.height == 0
        || layout.width > maximum_dimension
        || layout.height > maximum_dimension
        || layout.hot_x >= layout.width
        || layout.hot_y >= layout.height
        || layout.pitch == 0
        || !layout.pitch.is_multiple_of(4)
    {
        return false;
    }
    let mono = layout.format == CursorFormat::Monochrome;
    let row = if mono {
        (layout.width as u64).div_ceil(8)
    } else {
        layout.width as u64 * 4
    };
    let rows = layout.height as u64 * if mono { 2 } else { 1 };
    if (layout.pitch as u64) < row || (layout.pitch as u64) > (source.len() as u64) / rows {
        return false;
    }

    let pitch = layout.pitch as usize;
    let height = layout.height as usize;
    for y in 0..height {
        let row_offset = y * pitch;
        for x in 0..layout.width as usize {
            if mono {
                let byte = row_offset + x / 8;
                let bit = 0x80u8 >> (x % 8);
                if (source[byte] & source[height * pitch + byte] & bit) != 0 {
                    return false;
                }
            } else if layout.format == CursorFormat::MaskedColor {
                let pixel = row_offset + x * 4;
                if source[pixel + 3] >= 0x80
                    && (source[pixel] != 0 || source[pixel + 1] != 0 || source[pixel + 2] != 0)
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Un-premultiplies an SPS_ALPHA channel to the nearest straight byte, clamping RGB <= 255.
#[allow(dead_code)]
pub const fn straight_channel(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    let result = (channel as u32 * 255 + (alpha as u32) / 2) / alpha as u32;
    if result > 255 { 255 } else { result as u8 }
}

/// Integer canvas extents matching GTK input's truncated surface-size convention.
pub fn viewport_axis(point: i32, canvas: u32, widget: u32, scale: f64) -> Option<i32> {
    if !(scale > 0.0) || scale > 1024.0 || canvas == 0 || widget == 0 {
        return None;
    }
    let extent = canvas as f64 * scale;
    if !(extent <= i32::MAX as f64) {
        return None;
    }
    let extent_integer = extent as i32;
    let offset = if widget > extent_integer as u32 {
        ((widget - extent_integer as u32) / 2) as f64
    } else {
        0.0
    };
    let transformed = point as f64 * scale + offset;
    if !(transformed >= i32::MIN as f64 && transformed <= i32::MAX as f64) {
        return None;
    }
    let truncated = transformed as i32;
    Some(if transformed < truncated as f64 {
        truncated - 1
    } else {
        truncated
    })
}

pub fn canvas_axis(point: f64, canvas: u32, widget: u32, scale: f64) -> Option<i32> {
    let offset = viewport_axis(0, canvas, widget, scale)?;
    let position = (point - offset as f64) / scale;
    if !(position >= i32::MIN as f64 && position <= i32::MAX as f64) {
        return None;
    }
    let truncated = position as i32;
    Some(if position < truncated as f64 {
        truncated - 1
    } else {
        truncated
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OverlayInput {
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    pub shape_width: u32,
    pub shape_height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub widget_width: u32,
    pub widget_height: u32,
    pub device_scale: u32,
    pub scale_x: f64,
    pub scale_y: f64,
    pub texture_top_at_v0: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OverlayPlacement {
    pub visible: bool,
    pub framebuffer_width: u32,
    pub framebuffer_height: u32,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub u0: f64,
    pub v0: f64,
    pub u1: f64,
    pub v1: f64,
}

fn unit_fraction(value: f64) -> f64 {
    value.clamp(0.0, 1.0)
}

/// Clips the cursor in guest space before applying the GTK viewport transform.
pub fn overlay_placement(input: &OverlayInput) -> Option<OverlayPlacement> {
    if input.shape_width == 0
        || input.shape_height == 0
        || input.shape_width > i32::MAX as u32
        || input.shape_height > i32::MAX as u32
        || input.hot_x >= input.shape_width
        || input.hot_y >= input.shape_height
        || input.canvas_width > i32::MAX as u32
        || input.canvas_height > i32::MAX as u32
        || input.widget_width > i32::MAX as u32
        || input.widget_height > i32::MAX as u32
        || input.device_scale == 0
    {
        return None;
    }

    let framebuffer_width = input.widget_width as u64 * input.device_scale as u64;
    let framebuffer_height = input.widget_height as u64 * input.device_scale as u64;
    if framebuffer_width > i32::MAX as u64 || framebuffer_height > i32::MAX as u64 {
        return None;
    }
    let offset_x = viewport_axis(0, input.canvas_width, input.widget_width, input.scale_x)?;
    let offset_y = viewport_axis(0, input.canvas_height, input.widget_height, input.scale_y)?;

    let mut candidate = OverlayPlacement {
        framebuffer_width: framebuffer_width as u32,
        framebuffer_height: framebuffer_height as u32,
        ..OverlayPlacement::default()
    };

    let left = input.hotspot_x as i64 - input.hot_x as i64;
    let top = input.hotspot_y as i64 - input.hot_y as i64;
    let right = left + input.shape_width as i64;
    let bottom = top + input.shape_height as i64;
    let guest_left = left.max(0);
    let guest_top = top.max(0);
    let guest_right = right.min(input.canvas_width as i64);
    let guest_bottom = bottom.min(input.canvas_height as i64);
    if guest_left >= guest_right || guest_top >= guest_bottom {
        return Some(candidate);
    }

    let mapped_left = offset_x as f64 + guest_left as f64 * input.scale_x;
    let mapped_top = offset_y as f64 + guest_top as f64 * input.scale_y;
    let mapped_right = offset_x as f64 + guest_right as f64 * input.scale_x;
    let mapped_bottom = offset_y as f64 + guest_bottom as f64 * input.scale_y;
    let clipped_left = mapped_left.max(0.0);
    let clipped_top = mapped_top.max(0.0);
    let clipped_right = mapped_right.min(input.widget_width as f64);
    let clipped_bottom = mapped_bottom.min(input.widget_height as f64);
    if clipped_left >= clipped_right || clipped_top >= clipped_bottom {
        return Some(candidate);
    }

    let source_left = (guest_left - left) as f64 + (clipped_left - mapped_left) / input.scale_x;
    let source_top = (guest_top - top) as f64 + (clipped_top - mapped_top) / input.scale_y;
    let source_right = (guest_right - left) as f64 - (mapped_right - clipped_right) / input.scale_x;
    let source_bottom =
        (guest_bottom - top) as f64 - (mapped_bottom - clipped_bottom) / input.scale_y;
    let u_left = unit_fraction(source_left / input.shape_width as f64);
    let u_right = unit_fraction(source_right / input.shape_width as f64);
    let v_top = unit_fraction(source_top / input.shape_height as f64);
    let v_bottom = unit_fraction(source_bottom / input.shape_height as f64);
    if !(u_left >= 0.0
        && u_left < u_right
        && u_right <= 1.0
        && v_top >= 0.0
        && v_top < v_bottom
        && v_bottom <= 1.0)
    {
        return None;
    }

    let ds = input.device_scale as f64;
    candidate.x0 = clipped_left * ds;
    candidate.x1 = clipped_right * ds;
    candidate.y0 = (input.widget_height as f64 - clipped_bottom) * ds;
    candidate.y1 = (input.widget_height as f64 - clipped_top) * ds;
    candidate.u0 = u_left;
    candidate.u1 = u_right;
    candidate.v0 = if input.texture_top_at_v0 {
        v_bottom
    } else {
        1.0 - v_bottom
    };
    candidate.v1 = if input.texture_top_at_v0 {
        v_top
    } else {
        1.0 - v_top
    };
    candidate.visible = true;
    Some(candidate)
}
