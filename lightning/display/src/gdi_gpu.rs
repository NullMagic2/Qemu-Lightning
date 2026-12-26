//! Module: lightning.display.gdi_gpu
//! Purpose: OpenGL 3.3 core GDI offload executor with trusted shaders, PBOs, fences, and surfaces.
//! Created: 2026-12-25

use crate::gdi_controller::GdiGpuOps;
use crate::gdi_protocol::{
    StretchMapping, normalize_pattern_origin, packed_transfer_size, raster_clip_mapping,
    raster_source_view, rop3_uses_destination, rop3_uses_source, validate_clip_batch,
    validate_external_image, validate_gradient_inputs, validate_raster_inputs,
    validate_rop3_inputs,
};
use crate::gl::{
    self, EGL_DEVICE_EXT, EGL_DRM_RENDER_NODE_FILE_EXT, EGL_EXTENSIONS, EGL_NO_CONTEXT,
    EGL_NO_DISPLAY, EGL_TRUE, EGLAttrib, EGLContext, EGLDeviceEXT, GL_ALREADY_SIGNALED, GL_BGRA,
    GL_CLAMP_TO_EDGE, GL_COLOR, GL_COLOR_ATTACHMENT0, GL_COLOR_BUFFER_BIT, GL_COMPILE_STATUS,
    GL_CONDITION_SATISFIED, GL_DRAW_FRAMEBUFFER, GL_FALSE, GL_FRAGMENT_SHADER, GL_FRAMEBUFFER,
    GL_FRAMEBUFFER_COMPLETE, GL_LINK_STATUS, GL_MAP_READ_BIT, GL_MAP_UNSYNCHRONIZED_BIT,
    GL_MAP_WRITE_BIT, GL_MAX_TEXTURE_SIZE, GL_NEAREST, GL_NO_ERROR, GL_PIXEL_PACK_BUFFER,
    GL_PIXEL_UNPACK_BUFFER, GL_R8UI, GL_READ_FRAMEBUFFER, GL_RED_INTEGER, GL_RENDERER, GL_RGBA8,
    GL_SCISSOR_TEST, GL_STREAM_DRAW, GL_STREAM_READ, GL_SYNC_GPU_COMMANDS_COMPLETE, GL_TEXTURE_2D,
    GL_TEXTURE_HEIGHT, GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_WIDTH,
    GL_TEXTURE_WRAP_S, GL_TEXTURE_WRAP_T, GL_TEXTURE0, GL_TIMEOUT_EXPIRED, GL_TRIANGLES, GL_TRUE,
    GL_UNPACK_ROW_LENGTH, GL_UNSIGNED_BYTE, GL_VENDOR, GL_VERTEX_SHADER, GLenum, GLfloat, GLint,
    GLintptr, GLsizei, GLsizeiptr, GLsync, GLuint, StateGuard,
};
use crate::types::{
    LIGHTNING_GDI_GPU_UPLOAD_SLOTS, LIGHTNING_GDI_GRADIENT_TRIANGLE, LIGHTNING_GDI_MASK_COVERAGE8,
    LIGHTNING_GDI_MASK_MONO1, LIGHTNING_GDI_MASK_NONE, LIGHTNING_GDI_MASK_SPACE_NONE,
    LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_MAX_PENDING_FENCES, LIGHTNING_GDI_MAX_PIXEL_BYTES,
    LIGHTNING_GDI_MAX_RECTS, LIGHTNING_GDI_MAX_SURFACES, LIGHTNING_GDI_PATTERN_NONE,
    LIGHTNING_GDI_PATTERN_TILE, LIGHTNING_GDI_PIXEL_BYTES, LIGHTNING_GDI_RASTER_ALPHA_BLEND,
    LIGHTNING_GDI_RASTER_COLOR_KEY, LIGHTNING_GDI_RASTER_GUARDED_SOURCE,
    LIGHTNING_GDI_RASTER_SOURCE_32BPP, LIGHTNING_GDI_RASTER_SOURCE_ALPHA,
    LIGHTNING_GDI_ROP_SOURCE_NONE, LIGHTNING_GDI_ROP_SOURCE_SCREEN,
    LIGHTNING_GDI_ROP_SOURCE_UPLOAD, LIGHTNING_GDI_SOURCE_32BPP, LIGHTNING_GDI_SOURCE_ALPHA,
    LIGHTNING_GDI_STRETCH_COLORONCOLOR, LIGHTNING_GDI_STRETCH_NONE, LightningDisplayRect,
    LightningGdiExternalImage, LightningGdiExternalLookup, LightningGdiGpuDiagnostics,
    LightningGdiGpuImage, LightningGdiGpuResult, LightningGdiGradientOperands,
    LightningGdiRasterOperands,
};
use core::ffi::{CStr, c_char, c_int, c_void};
use std::os::unix::fs::FileTypeExt;

const MINIMUM_GL_VERSION: c_int = 33;
const MAXIMUM_IDENTITY_BYTES: usize = 8192;
const MAXIMUM_SHADER_LOG_BYTES: usize = 1024;
const COLOR_MAXIMUM: u32 = 255;

const VERTEX_SHADER: &CStr = c"#version 330 core
void main() {
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const FRAGMENT_SHADER: &CStr = c"#version 330 core
uniform sampler2D source_pixels;
uniform sampler2D destination_pixels;
uniform usampler2D mask_pixels;
uniform sampler2D pattern_pixels;
uniform ivec2 destination_origin;
uniform uint constant_alpha;
uniform uint source_flags;
uniform uint raster_operation;
uniform uint raster_inputs;
uniform uint raster_flags;
uniform uvec3 key_color;
uniform uint mask_space;
uniform ivec4 source_valid_rectangle;
uniform uint rop_table;
uniform uvec4 pattern_color;
uniform uint background_table;
uniform uint mask_kind;
uniform uint pattern_kind;
uniform ivec2 pattern_origin;
uniform ivec2 pattern_extent;
uniform uint stretch_mode;
uniform ivec2 stretch_source_origin;
uniform ivec2 stretch_source_extent;
uniform ivec2 stretch_clip_origin;
uniform ivec2 stretch_clip_extent;
layout(location=0) out vec4 result_color;
uvec4 evaluate_rop(uint table, uvec4 pattern, uvec4 source, uvec4 destination) {
    uvec4 result = uvec4(0u);
    for (uint index = 0u; index < 8u; ++index) {
        if ((table & (1u << index)) != 0u) {
            uvec4 term = (index & 4u) != 0u ? pattern : ~pattern;
            term &= (index & 2u) != 0u ? source : ~source;
            term &= (index & 1u) != 0u ? destination : ~destination;
            result |= term;
        }
    }
    return result & uvec4(255u);
}
int floor_256(int product) {
    return product >= 0 ? product / 256 : -((-product + 255) / 256);
}
int drawn_before(int first, int last, int y) {
    int count = 0;
    for (int column = first; column < last;) {
        int bit = column & 7;
        int span = min(8 - bit, last - column);
        uint window = ((texelFetch(mask_pixels, ivec2(column / 8, y), 0).r << uint(bit)) & 255u) >> uint(8 - span);
        window = window - ((window >> 1u) & 85u);
        window = (window & 51u) + ((window >> 2u) & 51u);
        count += int((window + (window >> 4u)) & 15u);
        column += span;
    }
    return count;
}
void main() {
    ivec2 p = ivec2(gl_FragCoord.xy) - destination_origin;
    ivec2 source_position = p;
    if (stretch_mode == 1u) {
        ivec2 local = ivec2(gl_FragCoord.xy) - stretch_clip_origin;
        ivec2 sample_offset = local * stretch_source_extent / stretch_clip_extent;
        if ((raster_flags & 1u) != 0u) sample_offset.x = stretch_source_extent.x - 1 - sample_offset.x;
        if ((raster_flags & 2u) != 0u) sample_offset.y = stretch_source_extent.y - 1 - sample_offset.y;
        source_position = stretch_source_origin + sample_offset;
    }
    uvec4 source = uvec4(0u);
    uvec4 destination = uvec4(0u);
    bool valid_source = all(greaterThanEqual(source_position, source_valid_rectangle.xy)) &&
        all(lessThan(source_position, source_valid_rectangle.xy + source_valid_rectangle.zw));
    if (valid_source && (raster_operation == 0u || (raster_inputs & 1u) != 0u))
        source = uvec4(floor(texelFetch(source_pixels, source_position, 0) * 255.0 + vec4(0.5)));
    if (raster_operation == 0u || (raster_inputs & 2u) != 0u)
        destination = uvec4(floor(texelFetch(destination_pixels, p, 0) * 255.0 + vec4(0.5)));
    if (!valid_source && (raster_inputs & 1u) != 0u &&
        ((raster_operation == 2u && rop_table == 204u) || (raster_flags & 4u) != 0u)) {
        result_color = vec4(destination) / 255.0;
        return;
    }
    if ((raster_flags & 4u) != 0u) {
        bool draw_source;
        if (mask_space == 2u) {
            uint mask_byte = texelFetch(mask_pixels, ivec2(source_position.x / 8, source_position.y), 0).r;
            draw_source = (mask_byte & (128u >> (uint(source_position.x) & 7u))) != 0u;
        } else {
            draw_source = any(notEqual(source.rgb, key_color));
        }
        result_color = vec4(draw_source ? source : destination) / 255.0;
        return;
    }
    if (raster_operation != 0u) {
        uvec4 pattern = pattern_color;
        uint table = rop_table;
        if (raster_operation == 2u) {
            if (pattern_kind == 2u) {
                ivec2 phase = ivec2(gl_FragCoord.xy);
                if (stretch_mode == 1u && mask_kind == 1u) {
                    phase.x = stretch_clip_origin.x +
                        drawn_before(stretch_clip_origin.x - destination_origin.x, p.x, p.y);
                }
                ivec2 tile = (phase - pattern_origin + pattern_extent) % pattern_extent;
                pattern = uvec4(floor(texelFetch(pattern_pixels, tile, 0) * 255.0 + vec4(0.5)));
            }
            if (mask_kind == 2u) {
                uint coverage = texelFetch(mask_pixels, p, 0).r;
                uvec4 result = destination;
                if (coverage == 255u) {
                    result = pattern;
                } else if (coverage != 0u) {
                    ivec3 product = int(coverage) * (ivec3(pattern.rgb) - ivec3(destination.rgb));
                    ivec3 change = ivec3(floor_256(product.r), floor_256(product.g), floor_256(product.b));
                    result = uvec4(ivec3(destination.rgb) + change, 0);
                }
                result_color = vec4(result) / 255.0;
                return;
            }
            if (mask_kind == 1u) {
                uint mask_byte = texelFetch(mask_pixels, ivec2(p.x / 8, p.y), 0).r;
                if ((mask_byte & (128u >> (uint(p.x) & 7u))) == 0u) {
                    table = background_table;
                }
            }
        }
        result_color = vec4(evaluate_rop(table, pattern, source, destination)) / 255.0;
        return;
    }
    uvec4 scaled = source * constant_alpha / 255u;
    if ((source_flags & 2u) == 0u) scaled.a = constant_alpha;
    uint alpha = (source_flags & 1u) != 0u ? scaled.a : constant_alpha;
    uvec4 result = min(uvec4(255u), destination * (255u-alpha) / 255u + scaled);
    result_color = vec4(result) / 255.0;
}
";

const GRADIENT_FRAGMENT_SHADER: &CStr = c"#version 330 core
uniform uint gradient_mode;
uniform ivec2 gradient_positions[3];
uniform ivec3 gradient_colors[3];
uniform ivec2 gradient_origin;
uniform ivec4 gradient_extents;
layout(location=0) out vec4 result_color;
int recurrence_steps(int count, int delta, int extent) {
    if (extent == 0) return 0;
    int numerator = count * delta - (extent >> 1);
    return numerator > 0 ? 1 + (numerator - 1) / extent : 0;
}
int interpolate(int first, int last, int count, int extent) {
    int steps = recurrence_steps(count, abs(last - first), extent);
    return first + (last > first ? steps : -steps);
}
ivec3 interpolate_color(ivec3 first, ivec3 last, int count, int extent) {
    return ivec3(interpolate(first.r, last.r, count, extent),
        interpolate(first.g, last.g, count, extent),
        interpolate(first.b, last.b, count, extent));
}
int edge_x(int first, int last, int count, int extent) {
    int distance = abs(last - first);
    int steps = extent == 0 ? (count > 0 ? distance : 0) :
        min(distance, recurrence_steps(count, distance, extent));
    return first + (last > first ? steps : -steps);
}
bool span(int column, int first, int last, bool solid) {
    return column >= min(first, last) && (solid ? column < max(first, last) : column <= max(first, last));
}
void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    ivec3 color;
    if (gradient_mode != 2u) {
        ivec2 first = min(gradient_positions[0], gradient_positions[1]);
        ivec2 last = max(gradient_positions[0], gradient_positions[1]);
        if (any(lessThan(pixel, first)) || any(greaterThanEqual(pixel, last))) discard;
        int extent = gradient_mode == 0u ? last.x - first.x : last.y - first.y;
        int count = gradient_mode == 0u ? pixel.x - first.x : pixel.y - first.y;
        color = extent <= 1 ? gradient_colors[0] >> 8 :
            interpolate_color(gradient_colors[0] >> 8, gradient_colors[1] >> 8, count, extent);
    } else {
        if (any(lessThan(pixel, gradient_extents.xy)) ||
            any(greaterThanEqual(pixel, gradient_extents.xy + gradient_extents.zw))) discard;
        ivec2 a = gradient_positions[0], b = gradient_positions[1], c = gradient_positions[2];
        if (all(equal(a, b)) || all(equal(a, c)) || all(equal(b, c))) discard;
        int y = pixel.y - gradient_origin.y;
        if (y < a.y || y >= c.y) discard;
        bool solid = all(equal(gradient_colors[0], gradient_colors[1])) &&
            all(equal(gradient_colors[0], gradient_colors[2]));
        int offset = gradient_origin.x - (solid ? 0 : 1);
        int n0 = y - a.y + 1;
        int x0 = edge_x(a.x, c.x, n0, c.y - a.y) + offset;
        ivec3 ca = gradient_colors[0] >> 8, cb = gradient_colors[1] >> 8, cc = gradient_colors[2] >> 8;
        ivec3 color0 = interpolate_color(ca, cc, n0, c.y - a.y);
        bool drawn = false;
        if (y <= b.y) {
            int n1 = y - a.y + 1;
            int x1 = edge_x(a.x, b.x, n1, b.y - a.y) + offset;
            if (span(pixel.x, x0, x1, solid)) {
                ivec3 color1 = interpolate_color(ca, cb, n1, b.y - a.y);
                color = solid ? ca : interpolate_color(color0, color1, abs(pixel.x - x0), abs(x1 - x0));
                drawn = true;
            }
        }
        if (y >= b.y) {
            int n2 = y - b.y;
            if (!solid) {
                int x2 = edge_x(b.x, c.x, n2, c.y - b.y) + offset;
                if (span(pixel.x, x0, x2, false)) {
                    ivec3 color2 = interpolate_color(cb, cc, n2, c.y - b.y);
                    color = interpolate_color(color0, color2, abs(pixel.x - x0), abs(x2 - x0));
                    drawn = true;
                }
            }
            int x2 = edge_x(b.x, c.x, n2 + 1, c.y - b.y) + offset;
            if (span(pixel.x, x0, x2, solid)) {
                ivec3 color2 = interpolate_color(cb, cc, n2 + 1, c.y - b.y);
                color = solid ? ca : interpolate_color(color0, color2, abs(pixel.x - x0), abs(x2 - x0));
                drawn = true;
            }
        }
        if (!drawn) discard;
    }
    result_color = vec4(vec3(color & ivec3(255)), 0.0) / 255.0;
}
";

#[derive(Clone, Copy, Default)]
struct Image {
    texture: GLuint,
    framebuffer: GLuint,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy)]
struct Fence {
    object: GLsync,
    ticket: u64,
}

impl Default for Fence {
    fn default() -> Self {
        Self {
            object: core::ptr::null_mut(),
            ticket: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct UploadBuffer {
    object: GLuint,
    used: u32,
    ticket: u64,
}

#[derive(Clone, Copy, Default)]
struct UploadSlice {
    slot: usize,
    offset: u32,
    bytes: u32,
}

#[derive(Clone, Copy, Default)]
struct SampledImage {
    texture: GLuint,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Default)]
struct Selection {
    target: u32,
    source: u32,
}

#[repr(u32)]
#[derive(Clone, Copy, Default)]
enum RasterOperation {
    #[default]
    Blend = 0,
    Rop3 = 1,
    Raster = 2,
}

const RASTER_INPUT_SOURCE: u32 = 1;
const RASTER_INPUT_DESTINATION: u32 = 2;

struct RasterParameters {
    operation: RasterOperation,
    inputs: u32,
    table: u32,
    pattern: u32,
    alpha: u32,
    flags: u32,
    background: u32,
    mask: u32,
    pattern_kind: u32,
    pattern_x: u32,
    pattern_y: u32,
    pattern_width: u32,
    pattern_height: u32,
    stretch: u32,
    raster_flags: u32,
    color_key: u32,
    mask_space: u32,
    valid_source: LightningDisplayRect,
    mappings: [StretchMapping; LIGHTNING_GDI_MAX_RECTS],
}

impl Default for RasterParameters {
    fn default() -> Self {
        Self {
            operation: RasterOperation::Blend,
            inputs: 0,
            table: 0,
            pattern: 0,
            alpha: 0,
            flags: 0,
            background: 0,
            mask: LIGHTNING_GDI_MASK_NONE,
            pattern_kind: LIGHTNING_GDI_PATTERN_NONE,
            pattern_x: 0,
            pattern_y: 0,
            pattern_width: 1,
            pattern_height: 1,
            stretch: LIGHTNING_GDI_STRETCH_NONE,
            raster_flags: 0,
            color_key: 0,
            mask_space: LIGHTNING_GDI_MASK_SPACE_NONE,
            valid_source: LightningDisplayRect::default(),
            mappings: [StretchMapping::default(); LIGHTNING_GDI_MAX_RECTS],
        }
    }
}

unsafe fn bounded_bytes(ptr: *const c_char) -> Option<&'static [u8]> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < MAXIMUM_IDENTITY_BYTES {
        if unsafe { *ptr.add(len) } == 0 {
            return Some(unsafe { core::slice::from_raw_parts(ptr.cast::<u8>(), len) });
        }
        len += 1;
    }
    None
}

unsafe fn copy_identity<const N: usize>(destination: &mut [c_char; N], ptr: *const c_char) -> bool {
    let Some(bytes) = (unsafe { bounded_bytes(ptr) }) else {
        return false;
    };
    let copied = bytes.len().min(N - 1);
    for (dst, &src) in destination.iter_mut().zip(&bytes[..copied]) {
        *dst = src as c_char;
    }
    destination[copied] = 0;
    true
}

fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

unsafe fn hardware_device(diagnostics: &mut LightningGdiGpuDiagnostics) -> bool {
    let display = unsafe { gl::epoxy_eglGetCurrentDisplay() };
    if display == EGL_NO_DISPLAY
        || !unsafe { gl::epoxy_has_egl_extension(EGL_NO_DISPLAY, c"EGL_EXT_device_query".as_ptr()) }
    {
        return false;
    }
    let mut device: EGLAttrib = 0;
    if unsafe { gl::epoxy_eglQueryDisplayAttribEXT(display, EGL_DEVICE_EXT, &mut device) }
        != EGL_TRUE
        || device == 0
    {
        return false;
    }
    let native = device as usize as EGLDeviceEXT;
    let ext_ptr = unsafe { gl::epoxy_eglQueryDeviceStringEXT(native, EGL_EXTENSIONS) };
    let Some(extensions) = (unsafe { bounded_bytes(ext_ptr) }) else {
        return false;
    };
    if contains_ascii_ci(extensions, b"egl_mesa_device_software")
        || !contains_ascii_ci(extensions, b"egl_ext_device_drm_render_node")
    {
        return false;
    }
    let node_ptr =
        unsafe { gl::epoxy_eglQueryDeviceStringEXT(native, EGL_DRM_RENDER_NODE_FILE_EXT) };
    let Some(node_bytes) = (unsafe { bounded_bytes(node_ptr) }) else {
        return false;
    };
    const PREFIX: &[u8] = b"/dev/dri/renderD";
    if node_bytes.len() <= PREFIX.len()
        || node_bytes.len() >= diagnostics.render_node.len()
        || !node_bytes.starts_with(PREFIX)
        || !node_bytes[PREFIX.len()..].iter().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Ok(node_str) = core::str::from_utf8(node_bytes) else {
        return false;
    };
    let is_char = std::fs::metadata(node_str)
        .map(|m| m.file_type().is_char_device())
        .unwrap_or(false);
    is_char && unsafe { copy_identity(&mut diagnostics.render_node, node_ptr) }
}

unsafe fn create_texture(width: u32, height: u32, format: GLint, transfer: GLenum) -> GLuint {
    let mut texture: GLuint = 0;
    unsafe {
        gl::epoxy_glGenTextures(1, &mut texture);
        gl::epoxy_glBindTexture(GL_TEXTURE_2D, texture);
        gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
        gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
        gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        gl::epoxy_glTexImage2D(
            GL_TEXTURE_2D,
            0,
            format,
            width as GLsizei,
            height as GLsizei,
            0,
            transfer,
            GL_UNSIGNED_BYTE,
            core::ptr::null(),
        );
    }
    texture
}

unsafe fn create_image(image: &mut Image, width: u32, height: u32) -> bool {
    image.texture = unsafe { create_texture(width, height, GL_RGBA8, GL_BGRA) };
    if image.texture == 0 {
        return false;
    }
    unsafe {
        gl::epoxy_glGenFramebuffers(1, &mut image.framebuffer);
        gl::epoxy_glBindFramebuffer(GL_FRAMEBUFFER, image.framebuffer);
        gl::epoxy_glFramebufferTexture2D(
            GL_FRAMEBUFFER,
            GL_COLOR_ATTACHMENT0,
            GL_TEXTURE_2D,
            image.texture,
            0,
        );
        gl::epoxy_glDrawBuffer(GL_COLOR_ATTACHMENT0);
        gl::epoxy_glReadBuffer(GL_COLOR_ATTACHMENT0);
        if gl::epoxy_glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE {
            return false;
        }
        let zero = [0.0f32; 4];
        gl::epoxy_glClearBufferfv(GL_COLOR, 0, zero.as_ptr());
    }
    image.width = width;
    image.height = height;
    image.texture != 0 && image.framebuffer != 0
}

unsafe fn delete_image(image: &mut Image) {
    unsafe {
        if image.framebuffer != 0 {
            gl::epoxy_glDeleteFramebuffers(1, &image.framebuffer);
        }
        if image.texture != 0 {
            gl::epoxy_glDeleteTextures(1, &image.texture);
        }
    }
    *image = Image::default();
}

unsafe fn report_shader_failure(object: GLuint, program: bool, stage: &str) {
    let mut log = [0 as c_char; MAXIMUM_SHADER_LOG_BYTES];
    let mut written: GLsizei = 0;
    unsafe {
        if program {
            gl::epoxy_glGetProgramInfoLog(
                object,
                log.len() as GLsizei,
                &mut written,
                log.as_mut_ptr(),
            );
        } else {
            gl::epoxy_glGetShaderInfoLog(
                object,
                log.len() as GLsizei,
                &mut written,
                log.as_mut_ptr(),
            );
        }
    }
    let len = if written > 0 {
        (written as usize).min(log.len() - 1)
    } else {
        0
    };
    let bytes: &[u8] =
        unsafe { core::slice::from_raw_parts(log.as_ptr().cast::<u8>(), len) };
    let msg = String::from_utf8_lossy(bytes);
    eprintln!("Lightning GDI trusted shader {stage} failed: {msg}");
}

unsafe fn compile_shader(kind: GLenum, source: &CStr) -> GLuint {
    let shader = unsafe { gl::epoxy_glCreateShader(kind) };
    if shader == 0 {
        return 0;
    }
    let ptr = source.as_ptr();
    let mut compiled: GLint = GL_FALSE as GLint;
    unsafe {
        gl::epoxy_glShaderSource(shader, 1, &ptr, core::ptr::null());
        gl::epoxy_glCompileShader(shader);
        gl::epoxy_glGetShaderiv(shader, GL_COMPILE_STATUS, &mut compiled);
    }
    if compiled != GL_TRUE as GLint {
        let stage = if kind == GL_VERTEX_SHADER {
            "vertex compilation"
        } else {
            "fragment compilation"
        };
        unsafe {
            report_shader_failure(shader, false, stage);
            gl::epoxy_glDeleteShader(shader);
        }
        return 0;
    }
    shader
}

unsafe fn create_program(pixel_shader: &CStr) -> GLuint {
    let vertex = unsafe { compile_shader(GL_VERTEX_SHADER, VERTEX_SHADER) };
    let fragment = unsafe { compile_shader(GL_FRAGMENT_SHADER, pixel_shader) };
    let mut program = 0;
    if vertex != 0 && fragment != 0 {
        unsafe {
            program = gl::epoxy_glCreateProgram();
            gl::epoxy_glAttachShader(program, vertex);
            gl::epoxy_glAttachShader(program, fragment);
            gl::epoxy_glLinkProgram(program);
            let mut linked: GLint = GL_FALSE as GLint;
            gl::epoxy_glGetProgramiv(program, GL_LINK_STATUS, &mut linked);
            if linked != GL_TRUE as GLint {
                report_shader_failure(program, true, "program linking");
                gl::epoxy_glDeleteProgram(program);
                program = 0;
            }
        }
    }
    unsafe {
        if vertex != 0 {
            gl::epoxy_glDeleteShader(vertex);
        }
        if fragment != 0 {
            gl::epoxy_glDeleteShader(fragment);
        }
    }
    program
}

unsafe fn blit(
    source: GLuint,
    destination: GLuint,
    from: LightningDisplayRect,
    to: LightningDisplayRect,
) {
    unsafe {
        gl::epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, source);
        gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, destination);
        gl::epoxy_glBlitFramebuffer(
            from.x as GLint,
            from.y as GLint,
            (from.x + from.width) as GLint,
            (from.y + from.height) as GLint,
            to.x as GLint,
            to.y as GLint,
            (to.x + to.width) as GLint,
            (to.y + to.height) as GLint,
            GL_COLOR_BUFFER_BIT,
            GL_NEAREST as GLenum,
        );
    }
}

fn selected_clip(
    destination: LightningDisplayRect,
    clips: &[LightningDisplayRect],
    index: usize,
) -> LightningDisplayRect {
    if clips.is_empty() {
        destination
    } else {
        clips[index]
    }
}

fn valid_pixels(destination: LightningDisplayRect, pixels: &[u8]) -> bool {
    packed_transfer_size(destination.width, destination.height)
        .is_some_and(|(_, total)| pixels.len() == total as usize)
}

pub struct LightningGdiGpu {
    context: EGLContext,
    canvas: Image,
    source: Image,
    destination: Image,
    surfaces: [Image; LIGHTNING_GDI_MAX_SURFACES],
    selection: Selection,
    mask: SampledImage,
    pattern: SampledImage,
    program: GLuint,
    gradient_program: GLuint,
    vao: GLuint,
    pbo: GLuint,
    gradient_mode_uniform: GLint,
    gradient_positions_uniform: GLint,
    gradient_colors_uniform: GLint,
    gradient_origin_uniform: GLint,
    gradient_extents_uniform: GLint,
    origin_uniform: GLint,
    alpha_uniform: GLint,
    flags_uniform: GLint,
    raster_uniform: GLint,
    inputs_uniform: GLint,
    rop_uniform: GLint,
    pattern_uniform: GLint,
    background_uniform: GLint,
    mask_uniform: GLint,
    pattern_kind_uniform: GLint,
    pattern_origin_uniform: GLint,
    pattern_extent_uniform: GLint,
    stretch_uniform: GLint,
    stretch_source_origin_uniform: GLint,
    stretch_source_extent_uniform: GLint,
    stretch_clip_origin_uniform: GLint,
    stretch_clip_extent_uniform: GLint,
    raster_flags_uniform: GLint,
    key_color_uniform: GLint,
    mask_space_uniform: GLint,
    source_valid_uniform: GLint,
    maximum_texture: u32,
    width: u32,
    height: u32,
    fences: [Fence; LIGHTNING_GDI_MAX_PENDING_FENCES],
    uploads: [UploadBuffer; LIGHTNING_GDI_GPU_UPLOAD_SLOTS],
    issued: u64,
    completed: u64,
    readback_ticket: u64,
    readback_bytes: u32,
    initialized: bool,
    lost: bool,
    diagnostics: LightningGdiGpuDiagnostics,
    external_lookup: LightningGdiExternalLookup,
    external_opaque: *mut c_void,
}

impl Default for LightningGdiGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningGdiGpu {
    pub fn new() -> Self {
        Self {
            context: EGL_NO_CONTEXT,
            canvas: Image::default(),
            source: Image::default(),
            destination: Image::default(),
            surfaces: [Image::default(); LIGHTNING_GDI_MAX_SURFACES],
            selection: Selection::default(),
            mask: SampledImage::default(),
            pattern: SampledImage::default(),
            program: 0,
            gradient_program: 0,
            vao: 0,
            pbo: 0,
            gradient_mode_uniform: -1,
            gradient_positions_uniform: -1,
            gradient_colors_uniform: -1,
            gradient_origin_uniform: -1,
            gradient_extents_uniform: -1,
            origin_uniform: -1,
            alpha_uniform: -1,
            flags_uniform: -1,
            raster_uniform: -1,
            inputs_uniform: -1,
            rop_uniform: -1,
            pattern_uniform: -1,
            background_uniform: -1,
            mask_uniform: -1,
            pattern_kind_uniform: -1,
            pattern_origin_uniform: -1,
            pattern_extent_uniform: -1,
            stretch_uniform: -1,
            stretch_source_origin_uniform: -1,
            stretch_source_extent_uniform: -1,
            stretch_clip_origin_uniform: -1,
            stretch_clip_extent_uniform: -1,
            raster_flags_uniform: -1,
            key_color_uniform: -1,
            mask_space_uniform: -1,
            source_valid_uniform: -1,
            maximum_texture: 0,
            width: 0,
            height: 0,
            fences: [Fence::default(); LIGHTNING_GDI_MAX_PENDING_FENCES],
            uploads: [UploadBuffer::default(); LIGHTNING_GDI_GPU_UPLOAD_SLOTS],
            issued: 0,
            completed: 0,
            readback_ticket: 0,
            readback_bytes: 0,
            initialized: false,
            lost: false,
            diagnostics: LightningGdiGpuDiagnostics::default(),
            external_lookup: None,
            external_opaque: core::ptr::null_mut(),
        }
    }

    fn current(&self) -> bool {
        self.context != EGL_NO_CONTEXT
            && unsafe { gl::epoxy_eglGetCurrentContext() } == self.context
    }

    fn gl_ok(&mut self) -> bool {
        let error = unsafe { gl::epoxy_glGetError() };
        if error == GL_NO_ERROR {
            return true;
        }
        self.diagnostics.gl_error = error;
        self.lost = true;
        false
    }

    fn resize_sampled(
        &mut self,
        is_mask: bool,
        width: u32,
        height: u32,
        format: GLint,
        transfer: GLenum,
    ) -> bool {
        let current = if is_mask { self.mask } else { self.pattern };
        if current.texture != 0 && current.width == width && current.height == height {
            return true;
        }
        unsafe { gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0) };
        let texture = unsafe { create_texture(width, height, format, transfer) };
        if texture == 0 || !self.gl_ok() {
            if texture != 0 {
                unsafe { gl::epoxy_glDeleteTextures(1, &texture) };
            }
            self.lost = true;
            return false;
        }
        if current.texture != 0 {
            unsafe { gl::epoxy_glDeleteTextures(1, &current.texture) };
        }
        let updated = SampledImage {
            texture,
            width,
            height,
        };
        if is_mask {
            self.mask = updated;
        } else {
            self.pattern = updated;
        }
        true
    }

    fn free_fence_index(&self) -> Option<usize> {
        self.fences.iter().position(|f| f.object.is_null())
    }

    fn ready(&self) -> LightningGdiGpuResult {
        if self.lost {
            return LightningGdiGpuResult::Lost;
        }
        if !self.initialized || !self.current() {
            return LightningGdiGpuResult::Unavailable;
        }
        if self.free_fence_index().is_none() || self.issued == u64::MAX {
            return LightningGdiGpuResult::Busy;
        }
        LightningGdiGpuResult::Ready
    }

    fn checkpoint_inner(&mut self) -> (LightningGdiGpuResult, u64) {
        if !self.gl_ok() {
            return (LightningGdiGpuResult::Lost, 0);
        }
        let Some(slot) = self.free_fence_index() else {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        };
        let sync = unsafe { gl::epoxy_glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0) };
        if sync.is_null() {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }
        self.issued += 1;
        let ticket = self.issued;
        self.fences[slot] = Fence {
            object: sync,
            ticket,
        };
        unsafe { gl::epoxy_glFlush() };
        if !self.gl_ok() {
            return (LightningGdiGpuResult::Lost, 0);
        }
        (LightningGdiGpuResult::Pending, ticket)
    }

    fn take_selection(&mut self) -> Selection {
        let sel = self.selection;
        self.selection = Selection::default();
        sel
    }

    fn surface_image(&self, surface: u32) -> Option<Image> {
        if surface == 0 {
            return Some(self.canvas);
        }
        let idx = surface as usize;
        if idx >= self.surfaces.len() || self.surfaces[idx].framebuffer == 0 {
            return None;
        }
        Some(self.surfaces[idx])
    }

    fn count_surface_use(&mut self, sel: Selection) {
        if sel.target != 0 || sel.source != 0 {
            self.diagnostics.surface_batches = self.diagnostics.surface_batches.saturating_add(1);
        }
    }

    fn free_upload(&mut self, bytes: usize) -> Option<UploadSlice> {
        if bytes == 0
            || bytes > LIGHTNING_GDI_MAX_PIXEL_BYTES as usize
            || !bytes.is_multiple_of(LIGHTNING_GDI_PIXEL_BYTES as usize)
        {
            return None;
        }
        for (idx, slot) in self.uploads.iter().enumerate() {
            let offset = if slot.ticket <= self.completed {
                0
            } else {
                slot.used
            };
            if offset <= LIGHTNING_GDI_MAX_PIXEL_BYTES
                && bytes as u32 <= LIGHTNING_GDI_MAX_PIXEL_BYTES - offset
            {
                return Some(UploadSlice {
                    slot: idx,
                    offset,
                    bytes: bytes as u32,
                });
            }
        }
        self.diagnostics.upload_staging_busy =
            self.diagnostics.upload_staging_busy.saturating_add(1);
        None
    }

    fn commit_upload(&mut self, slice: UploadSlice, ticket: u64) {
        self.uploads[slice.slot].used = slice.offset + slice.bytes;
        self.uploads[slice.slot].ticket = ticket;
    }

    fn stage_upload(&mut self, slice: UploadSlice, pixels: &[u8]) -> bool {
        let buffer = self.uploads[slice.slot].object;
        unsafe {
            gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, buffer);
            let mapped = gl::epoxy_glMapBufferRange(
                GL_PIXEL_UNPACK_BUFFER,
                slice.offset as GLintptr,
                slice.bytes as GLsizeiptr,
                GL_MAP_WRITE_BIT | GL_MAP_UNSYNCHRONIZED_BIT,
            );
            if mapped.is_null() {
                self.lost = true;
                return false;
            }
            core::ptr::copy_nonoverlapping(pixels.as_ptr(), mapped.cast::<u8>(), slice.bytes as usize);
            if gl::epoxy_glUnmapBuffer(GL_PIXEL_UNPACK_BUFFER) == 0 {
                self.lost = true;
                return false;
            }
        }
        self.gl_ok()
    }

    fn upload_source(
        &mut self,
        slice: UploadSlice,
        destination: LightningDisplayRect,
        pixels: &[u8],
    ) -> bool {
        if !self.stage_upload(slice, pixels) {
            return false;
        }
        unsafe {
            gl::epoxy_glActiveTexture(GL_TEXTURE0);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.source.texture);
            gl::epoxy_glTexSubImage2D(
                GL_TEXTURE_2D,
                0,
                0,
                0,
                destination.width as GLsizei,
                destination.height as GLsizei,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                slice.offset as usize as *const c_void,
            );
        }
        self.gl_ok()
    }

    unsafe fn upload_span(
        texture: GLuint,
        width: u32,
        height: u32,
        format: GLenum,
        row_length: u32,
        offset: u32,
    ) {
        unsafe {
            gl::epoxy_glActiveTexture(GL_TEXTURE0);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, texture);
            gl::epoxy_glPixelStorei(GL_UNPACK_ROW_LENGTH, row_length as GLint);
            gl::epoxy_glTexSubImage2D(
                GL_TEXTURE_2D,
                0,
                0,
                0,
                width as GLsizei,
                height as GLsizei,
                format,
                GL_UNSIGNED_BYTE,
                offset as usize as *const c_void,
            );
            gl::epoxy_glPixelStorei(GL_UNPACK_ROW_LENGTH, 0);
        }
    }

    unsafe fn draw_raster(
        &self,
        target: Image,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        params: &RasterParameters,
    ) {
        let valid = if params.valid_source.width == 0 {
            LightningDisplayRect {
                x: 0,
                y: 0,
                width: self.source.width,
                height: self.source.height,
            }
        } else {
            params.valid_source
        };
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, target.framebuffer);
            gl::epoxy_glViewport(
                destination.x as GLint,
                destination.y as GLint,
                destination.width as GLsizei,
                destination.height as GLsizei,
            );
            gl::epoxy_glBindVertexArray(self.vao);
            gl::epoxy_glUseProgram(self.program);
            gl::epoxy_glUniform2i(
                self.origin_uniform,
                destination.x as GLint,
                destination.y as GLint,
            );
            gl::epoxy_glUniform1ui(self.alpha_uniform, params.alpha);
            gl::epoxy_glUniform1ui(self.flags_uniform, params.flags);
            gl::epoxy_glUniform1ui(self.raster_uniform, params.operation as u32);
            gl::epoxy_glUniform1ui(self.inputs_uniform, params.inputs);
            gl::epoxy_glUniform1ui(self.rop_uniform, params.table);
            gl::epoxy_glUniform1ui(self.background_uniform, params.background);
            gl::epoxy_glUniform1ui(self.mask_uniform, params.mask);
            gl::epoxy_glUniform1ui(self.pattern_kind_uniform, params.pattern_kind);
            gl::epoxy_glUniform2i(
                self.pattern_origin_uniform,
                params.pattern_x as GLint,
                params.pattern_y as GLint,
            );
            gl::epoxy_glUniform2i(
                self.pattern_extent_uniform,
                params.pattern_width as GLint,
                params.pattern_height as GLint,
            );
            gl::epoxy_glUniform1ui(self.stretch_uniform, params.stretch);
            gl::epoxy_glUniform1ui(self.raster_flags_uniform, params.raster_flags);
            gl::epoxy_glUniform1ui(self.mask_space_uniform, params.mask_space);
            gl::epoxy_glUniform4i(
                self.source_valid_uniform,
                valid.x as GLint,
                valid.y as GLint,
                valid.width as GLint,
                valid.height as GLint,
            );
            gl::epoxy_glUniform3ui(
                self.key_color_uniform,
                (params.color_key >> 16) & COLOR_MAXIMUM,
                (params.color_key >> 8) & COLOR_MAXIMUM,
                params.color_key & COLOR_MAXIMUM,
            );
            gl::epoxy_glUniform4ui(
                self.pattern_uniform,
                (params.pattern >> 16) & COLOR_MAXIMUM,
                (params.pattern >> 8) & COLOR_MAXIMUM,
                params.pattern & COLOR_MAXIMUM,
                params.pattern >> 24,
            );
            gl::epoxy_glActiveTexture(GL_TEXTURE0);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.source.texture);
            gl::epoxy_glActiveTexture(GL_TEXTURE0 + 1);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.destination.texture);
            gl::epoxy_glActiveTexture(GL_TEXTURE0 + 2);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.mask.texture);
            gl::epoxy_glActiveTexture(GL_TEXTURE0 + 3);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.pattern.texture);
            gl::epoxy_glEnable(GL_SCISSOR_TEST);

            let count = clips.len().max(1);
            for i in 0..count {
                let clip = selected_clip(destination, clips, i);
                if params.stretch == LIGHTNING_GDI_STRETCH_COLORONCOLOR {
                    let src = params.mappings[i].source;
                    gl::epoxy_glUniform2i(
                        self.stretch_source_origin_uniform,
                        src.x as GLint,
                        src.y as GLint,
                    );
                    gl::epoxy_glUniform2i(
                        self.stretch_source_extent_uniform,
                        src.width as GLint,
                        src.height as GLint,
                    );
                    gl::epoxy_glUniform2i(
                        self.stretch_clip_origin_uniform,
                        clip.x as GLint,
                        clip.y as GLint,
                    );
                    gl::epoxy_glUniform2i(
                        self.stretch_clip_extent_uniform,
                        clip.width as GLint,
                        clip.height as GLint,
                    );
                }
                gl::epoxy_glScissor(
                    clip.x as GLint,
                    clip.y as GLint,
                    clip.width as GLsizei,
                    clip.height as GLsizei,
                );
                gl::epoxy_glDrawArrays(GL_TRIANGLES, 0, 3);
            }
        }
    }

    pub fn external_available(&self) -> bool {
        self.external_lookup.is_some() && self.initialized && !self.lost
    }

    pub fn image(&self) -> Option<LightningGdiGpuImage> {
        if !self.initialized || self.lost || self.completed != self.issued {
            return None;
        }
        Some(LightningGdiGpuImage {
            texture: self.canvas.texture,
            framebuffer: self.canvas.framebuffer,
            width: self.width,
            height: self.height,
            y_0_top: false,
        })
    }

    pub fn copy_regions_for_publication(
        &mut self,
        framebuffer: u32,
        width: u32,
        height: u32,
        rectangles: &[LightningDisplayRect],
    ) -> (LightningGdiGpuResult, u64) {
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let full = LightningDisplayRect {
            x: 0,
            y: 0,
            width,
            height,
        };
        if framebuffer == 0
            || framebuffer == self.canvas.framebuffer
            || width != self.width
            || height != self.height
            || rectangles.is_empty()
            || !validate_clip_batch(width, height, full, rectangles)
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let _guard = unsafe { StateGuard::new() };
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, framebuffer);
            if gl::epoxy_glCheckFramebufferStatus(GL_DRAW_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE {
                return (LightningGdiGpuResult::Invalid, 0);
            }
            for &rect in rectangles {
                blit(self.canvas.framebuffer, framebuffer, rect, rect);
            }
        }
        self.checkpoint_inner()
    }
}

pub fn context_hardware(diagnostics: &mut LightningGdiGpuDiagnostics) -> bool {
    unsafe {
        if gl::epoxy_eglGetCurrentContext() == EGL_NO_CONTEXT
            || !gl::epoxy_is_desktop_gl()
            || gl::epoxy_gl_version() < MINIMUM_GL_VERSION
        {
            return false;
        }
        let renderer = gl::epoxy_glGetString(GL_RENDERER).cast::<c_char>();
        let vendor = gl::epoxy_glGetString(GL_VENDOR).cast::<c_char>();
        if !copy_identity(&mut diagnostics.renderer, renderer)
            || !copy_identity(&mut diagnostics.vendor, vendor)
        {
            return false;
        }
        let Some(r_bytes) = bounded_bytes(renderer) else {
            return false;
        };
        !contains_ascii_ci(r_bytes, b"llvmpipe")
            && !contains_ascii_ci(r_bytes, b"softpipe")
            && !contains_ascii_ci(r_bytes, b"swrast")
            && !contains_ascii_ci(r_bytes, b"swiftshader")
            && !contains_ascii_ci(r_bytes, b"software")
            && !contains_ascii_ci(r_bytes, b"gdi generic")
            && hardware_device(diagnostics)
    }
}

impl GdiGpuOps for LightningGdiGpu {
    fn set_external_lookup(&mut self, lookup: LightningGdiExternalLookup, opaque: *mut c_void) {
        self.external_lookup = lookup;
        self.external_opaque = opaque;
    }

    fn initialize(&mut self, width: u32, height: u32) -> (LightningGdiGpuResult, u64) {
        if width == 0
            || height == 0
            || width > LIGHTNING_GDI_MAX_DIMENSION
            || height > LIGHTNING_GDI_MAX_DIMENSION
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        if self.initialized || self.context != EGL_NO_CONTEXT {
            return (LightningGdiGpuResult::Busy, 0);
        }
        if !context_hardware(&mut self.diagnostics) {
            return (LightningGdiGpuResult::Unavailable, 0);
        }
        unsafe { gl::drain_preexisting_errors() };
        let mut maximum_texture: GLint = 0;
        unsafe { gl::epoxy_glGetIntegerv(GL_MAX_TEXTURE_SIZE, &mut maximum_texture) };
        if maximum_texture < 0
            || width > maximum_texture as u32
            || height > maximum_texture as u32
        {
            return (LightningGdiGpuResult::Unavailable, 0);
        }
        self.context = unsafe { gl::epoxy_eglGetCurrentContext() };
        self.maximum_texture = maximum_texture as u32;
        let _guard = unsafe { StateGuard::new() };

        if !unsafe { create_image(&mut self.canvas, width, height) }
            || !unsafe { create_image(&mut self.source, width, height) }
            || !unsafe { create_image(&mut self.destination, width, height) }
        {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }
        if !self.resize_sampled(true, 1, 1, GL_R8UI, GL_RED_INTEGER)
            || !self.resize_sampled(false, 1, 1, GL_RGBA8, GL_BGRA)
        {
            return (LightningGdiGpuResult::Lost, 0);
        }
        self.program = unsafe { create_program(FRAGMENT_SHADER) };
        self.gradient_program = unsafe { create_program(GRADIENT_FRAGMENT_SHADER) };
        unsafe {
            gl::epoxy_glGenVertexArrays(1, &mut self.vao);
            gl::epoxy_glGenBuffers(1, &mut self.pbo);
            gl::epoxy_glBindBuffer(GL_PIXEL_PACK_BUFFER, self.pbo);
            let canvas_bytes =
                width as u64 * height as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64;
            let staging_bytes = canvas_bytes.min(LIGHTNING_GDI_MAX_PIXEL_BYTES as u64) as GLsizeiptr;
            gl::epoxy_glBufferData(
                GL_PIXEL_PACK_BUFFER,
                staging_bytes,
                core::ptr::null(),
                GL_STREAM_READ,
            );
            for slot in &mut self.uploads {
                gl::epoxy_glGenBuffers(1, &mut slot.object);
                gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, slot.object);
                gl::epoxy_glBufferData(
                    GL_PIXEL_UNPACK_BUFFER,
                    LIGHTNING_GDI_MAX_PIXEL_BYTES as GLsizeiptr,
                    core::ptr::null(),
                    GL_STREAM_DRAW,
                );
                if slot.object == 0 {
                    self.lost = true;
                    return (LightningGdiGpuResult::Lost, 0);
                }
            }
        }
        if self.program == 0 || self.gradient_program == 0 || self.vao == 0 || self.pbo == 0 {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }

        let u = |prog: GLuint, name: &CStr| unsafe {
            gl::epoxy_glGetUniformLocation(prog, name.as_ptr())
        };
        let source_uniform = u(self.program, c"source_pixels");
        let destination_uniform = u(self.program, c"destination_pixels");
        let mask_pixels_uniform = u(self.program, c"mask_pixels");
        let pattern_pixels_uniform = u(self.program, c"pattern_pixels");
        self.origin_uniform = u(self.program, c"destination_origin");
        self.alpha_uniform = u(self.program, c"constant_alpha");
        self.flags_uniform = u(self.program, c"source_flags");
        self.raster_uniform = u(self.program, c"raster_operation");
        self.inputs_uniform = u(self.program, c"raster_inputs");
        self.rop_uniform = u(self.program, c"rop_table");
        self.pattern_uniform = u(self.program, c"pattern_color");
        self.background_uniform = u(self.program, c"background_table");
        self.mask_uniform = u(self.program, c"mask_kind");
        self.pattern_kind_uniform = u(self.program, c"pattern_kind");
        self.pattern_origin_uniform = u(self.program, c"pattern_origin");
        self.pattern_extent_uniform = u(self.program, c"pattern_extent");
        self.stretch_uniform = u(self.program, c"stretch_mode");
        self.stretch_source_origin_uniform = u(self.program, c"stretch_source_origin");
        self.stretch_source_extent_uniform = u(self.program, c"stretch_source_extent");
        self.stretch_clip_origin_uniform = u(self.program, c"stretch_clip_origin");
        self.stretch_clip_extent_uniform = u(self.program, c"stretch_clip_extent");
        self.raster_flags_uniform = u(self.program, c"raster_flags");
        self.key_color_uniform = u(self.program, c"key_color");
        self.mask_space_uniform = u(self.program, c"mask_space");
        self.source_valid_uniform = u(self.program, c"source_valid_rectangle");

        if [
            source_uniform,
            destination_uniform,
            mask_pixels_uniform,
            pattern_pixels_uniform,
            self.origin_uniform,
            self.alpha_uniform,
            self.flags_uniform,
            self.raster_uniform,
            self.inputs_uniform,
            self.rop_uniform,
            self.pattern_uniform,
            self.background_uniform,
            self.mask_uniform,
            self.pattern_kind_uniform,
            self.pattern_origin_uniform,
            self.pattern_extent_uniform,
            self.stretch_uniform,
            self.stretch_source_origin_uniform,
            self.stretch_source_extent_uniform,
            self.stretch_clip_origin_uniform,
            self.stretch_clip_extent_uniform,
            self.raster_flags_uniform,
            self.key_color_uniform,
            self.mask_space_uniform,
            self.source_valid_uniform,
        ]
        .iter()
        .any(|&loc| loc < 0)
        {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }

        self.gradient_mode_uniform = u(self.gradient_program, c"gradient_mode");
        self.gradient_positions_uniform = u(self.gradient_program, c"gradient_positions[0]");
        self.gradient_colors_uniform = u(self.gradient_program, c"gradient_colors[0]");
        self.gradient_origin_uniform = u(self.gradient_program, c"gradient_origin");
        self.gradient_extents_uniform = u(self.gradient_program, c"gradient_extents");
        if [
            self.gradient_mode_uniform,
            self.gradient_positions_uniform,
            self.gradient_colors_uniform,
            self.gradient_origin_uniform,
            self.gradient_extents_uniform,
        ]
        .iter()
        .any(|&loc| loc < 0)
        {
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }

        unsafe {
            gl::epoxy_glUseProgram(self.program);
            gl::epoxy_glUniform1i(source_uniform, 0);
            gl::epoxy_glUniform1i(destination_uniform, 1);
            gl::epoxy_glUniform1i(mask_pixels_uniform, 2);
            gl::epoxy_glUniform1i(pattern_pixels_uniform, 3);
        }
        self.width = width;
        self.height = height;
        self.initialized = true;
        self.checkpoint_inner()
    }

    fn select(&mut self, target: u32, source: u32) -> bool {
        self.selection = Selection { target, source };
        (target as usize) < LIGHTNING_GDI_MAX_SURFACES
            && (source as usize) < LIGHTNING_GDI_MAX_SURFACES
    }

    fn surface_create(
        &mut self,
        surface: u32,
        width: u32,
        height: u32,
    ) -> (LightningGdiGpuResult, u64) {
        self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let idx = surface as usize;
        if idx == 0
            || idx >= self.surfaces.len()
            || self.surfaces[idx].framebuffer != 0
            || width == 0
            || height == 0
            || width > self.width
            || height > self.height
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let _guard = unsafe { StateGuard::new() };
        unsafe { gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0) };
        let mut image = Image::default();
        if !unsafe { create_image(&mut image, width, height) } || !self.gl_ok() {
            unsafe { delete_image(&mut image) };
            self.lost = true;
            return (LightningGdiGpuResult::Lost, 0);
        }
        self.surfaces[idx] = image;
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.surface_creates = self.diagnostics.surface_creates.saturating_add(1);
            self.diagnostics.surface_live = self.diagnostics.surface_live.saturating_add(1);
            self.diagnostics.surface_bytes = self.diagnostics.surface_bytes.saturating_add(
                width as u64 * height as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64,
            );
        }
        (submitted, ticket)
    }

    fn surface_destroy(&mut self, surface: u32) -> (LightningGdiGpuResult, u64) {
        self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let idx = surface as usize;
        if idx == 0 || idx >= self.surfaces.len() || self.surfaces[idx].framebuffer == 0 {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let bytes = self.surfaces[idx].width as u64
            * self.surfaces[idx].height as u64
            * LIGHTNING_GDI_PIXEL_BYTES as u64;
        let _guard = unsafe { StateGuard::new() };
        unsafe { delete_image(&mut self.surfaces[idx]) };
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.surface_destroys =
                self.diagnostics.surface_destroys.saturating_add(1);
            self.diagnostics.surface_live = self.diagnostics.surface_live.saturating_sub(1);
            self.diagnostics.surface_bytes = self.diagnostics.surface_bytes.saturating_sub(bytes);
        }
        (submitted, ticket)
    }

    fn fill(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        bgra: u32,
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let Some(target) = self.surface_image(sel.target) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if sel.source != 0 || !validate_clip_batch(target.width, target.height, destination, clips)
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let _guard = unsafe { StateGuard::new() };
        let color: [GLfloat; 4] = [
            ((bgra >> 16) & COLOR_MAXIMUM) as f32 / COLOR_MAXIMUM as f32,
            ((bgra >> 8) & COLOR_MAXIMUM) as f32 / COLOR_MAXIMUM as f32,
            (bgra & COLOR_MAXIMUM) as f32 / COLOR_MAXIMUM as f32,
            (bgra >> 24) as f32 / COLOR_MAXIMUM as f32,
        ];
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, target.framebuffer);
            gl::epoxy_glEnable(GL_SCISSOR_TEST);
            for i in 0..clips.len().max(1) {
                let clip = selected_clip(destination, clips, i);
                gl::epoxy_glScissor(
                    clip.x as GLint,
                    clip.y as GLint,
                    clip.width as GLsizei,
                    clip.height as GLsizei,
                );
                gl::epoxy_glClearBufferfv(GL_COLOR, 0, color.as_ptr());
            }
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.fill_batches = self.diagnostics.fill_batches.saturating_add(1);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn copy(
        &mut self,
        destination: LightningDisplayRect,
        source_x: u32,
        source_y: u32,
        clips: &[LightningDisplayRect],
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let source_rect = LightningDisplayRect {
            x: source_x,
            y: source_y,
            width: destination.width,
            height: destination.height,
        };
        let (Some(target), Some(origin)) =
            (self.surface_image(sel.target), self.surface_image(sel.source))
        else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if !validate_clip_batch(target.width, target.height, destination, clips)
            || !validate_clip_batch(origin.width, origin.height, source_rect, &[])
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let _guard = unsafe { StateGuard::new() };
        let scratch = LightningDisplayRect {
            x: 0,
            y: 0,
            width: destination.width,
            height: destination.height,
        };
        unsafe {
            blit(origin.framebuffer, self.source.framebuffer, source_rect, scratch);
            for i in 0..clips.len().max(1) {
                let clip = selected_clip(destination, clips, i);
                let from = LightningDisplayRect {
                    x: clip.x - destination.x,
                    y: clip.y - destination.y,
                    width: clip.width,
                    height: clip.height,
                };
                blit(self.source.framebuffer, target.framebuffer, from, clip);
            }
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.copy_batches = self.diagnostics.copy_batches.saturating_add(1);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn external_image(
        &mut self,
        destination: LightningDisplayRect,
        source_x: u32,
        source_y: u32,
        clips: &[LightningDisplayRect],
        image: &LightningGdiExternalImage,
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        if sel.target != 0
            || sel.source != 0
            || !validate_clip_batch(self.canvas.width, self.canvas.height, destination, clips)
            || !validate_external_image(
                self.width,
                self.height,
                destination,
                source_x,
                source_y,
                image,
            )
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let Some(lookup) = self.external_lookup else {
            return (LightningGdiGpuResult::Unavailable, 0);
        };
        let _guard = unsafe { StateGuard::new() };
        let mut texture = 0u32;
        if !unsafe { lookup(self.external_opaque, image, &mut texture) } || texture == 0 {
            self.diagnostics.external_image_missing =
                self.diagnostics.external_image_missing.saturating_add(1);
            return (LightningGdiGpuResult::SourceGone, 0);
        }
        let mut width: GLint = 0;
        let mut height: GLint = 0;
        unsafe {
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, texture);
            gl::epoxy_glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, GL_TEXTURE_WIDTH, &mut width);
            gl::epoxy_glGetTexLevelParameteriv(GL_TEXTURE_2D, 0, GL_TEXTURE_HEIGHT, &mut height);
        }
        if !self.gl_ok() {
            return (LightningGdiGpuResult::Lost, 0);
        }
        if width != image.width as GLint || height != image.height as GLint {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let complete = unsafe {
            gl::epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, self.source.framebuffer);
            gl::epoxy_glFramebufferTexture2D(
                GL_READ_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                texture,
                0,
            );
            let ok = gl::epoxy_glCheckFramebufferStatus(GL_READ_FRAMEBUFFER)
                == GL_FRAMEBUFFER_COMPLETE;
            if ok {
                for i in 0..clips.len().max(1) {
                    let clip = selected_clip(destination, clips, i);
                    let from = LightningDisplayRect {
                        x: source_x + clip.x - destination.x,
                        y: source_y + clip.y - destination.y,
                        width: clip.width,
                        height: clip.height,
                    };
                    blit(self.source.framebuffer, self.canvas.framebuffer, from, clip);
                }
            }
            gl::epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, self.source.framebuffer);
            gl::epoxy_glFramebufferTexture2D(
                GL_READ_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                self.source.texture,
                0,
            );
            ok
        };
        if !self.gl_ok() {
            return (LightningGdiGpuResult::Lost, 0);
        }
        if !complete {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.copy_batches = self.diagnostics.copy_batches.saturating_add(1);
            self.diagnostics.external_image_batches =
                self.diagnostics.external_image_batches.saturating_add(1);
        }
        (submitted, ticket)
    }

    fn upload(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        pixels: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let Some(target) = self.surface_image(sel.target) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if sel.source != 0
            || !validate_clip_batch(target.width, target.height, destination, clips)
            || !valid_pixels(destination, pixels)
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let Some(staging) = self.free_upload(pixels.len()) else {
            return (LightningGdiGpuResult::Busy, 0);
        };
        let _guard = unsafe { StateGuard::new() };
        if !self.upload_source(staging, destination, pixels) {
            return (LightningGdiGpuResult::Lost, 0);
        }
        unsafe {
            for i in 0..clips.len().max(1) {
                let clip = selected_clip(destination, clips, i);
                let from = LightningDisplayRect {
                    x: clip.x - destination.x,
                    y: clip.y - destination.y,
                    width: clip.width,
                    height: clip.height,
                };
                blit(self.source.framebuffer, target.framebuffer, from, clip);
            }
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.commit_upload(staging, ticket);
            self.diagnostics.upload_batches = self.diagnostics.upload_batches.saturating_add(1);
            self.diagnostics.uploaded_bytes = self
                .diagnostics
                .uploaded_bytes
                .saturating_add(pixels.len() as u64);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn blend(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        pixels: &[u8],
        alpha: u32,
        flags: u32,
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let Some(target) = self.surface_image(sel.target) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if sel.source != 0
            || !validate_clip_batch(target.width, target.height, destination, clips)
            || !valid_pixels(destination, pixels)
            || alpha > COLOR_MAXIMUM
            || (flags & !(LIGHTNING_GDI_SOURCE_ALPHA | LIGHTNING_GDI_SOURCE_32BPP)) != 0
            || ((flags & LIGHTNING_GDI_SOURCE_ALPHA) != 0
                && (flags & LIGHTNING_GDI_SOURCE_32BPP) == 0)
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let Some(staging) = self.free_upload(pixels.len()) else {
            return (LightningGdiGpuResult::Busy, 0);
        };
        let _guard = unsafe { StateGuard::new() };
        if !self.upload_source(staging, destination, pixels) {
            return (LightningGdiGpuResult::Lost, 0);
        }
        unsafe {
            blit(
                target.framebuffer,
                self.destination.framebuffer,
                destination,
                LightningDisplayRect {
                    x: 0,
                    y: 0,
                    width: destination.width,
                    height: destination.height,
                },
            );
        }
        let params = RasterParameters {
            alpha,
            flags,
            ..RasterParameters::default()
        };
        unsafe { self.draw_raster(target, destination, clips, &params) };
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.commit_upload(staging, ticket);
            self.diagnostics.blend_batches = self.diagnostics.blend_batches.saturating_add(1);
            self.diagnostics.uploaded_bytes = self
                .diagnostics
                .uploaded_bytes
                .saturating_add(pixels.len() as u64);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn rop3(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        source_x: u32,
        source_y: u32,
        pixels: &[u8],
        source_flags: u32,
        pattern: u32,
        table: u32,
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let (Some(target), Some(origin)) =
            (self.surface_image(sel.target), self.surface_image(sel.source))
        else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if (sel.source != 0 && source_flags != LIGHTNING_GDI_ROP_SOURCE_SCREEN)
            || !validate_clip_batch(target.width, target.height, destination, clips)
            || pixels.len() > LIGHTNING_GDI_MAX_PIXEL_BYTES as usize
            || !validate_rop3_inputs(
                target.width,
                target.height,
                destination,
                source_x,
                source_y,
                source_flags,
                pattern,
                table,
                pixels.len() as u32,
                origin.width,
                origin.height,
            )
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let staging = if source_flags == LIGHTNING_GDI_ROP_SOURCE_UPLOAD {
            match self.free_upload(pixels.len()) {
                Some(s) => Some(s),
                None => return (LightningGdiGpuResult::Busy, 0),
            }
        } else {
            None
        };
        let _guard = unsafe { StateGuard::new() };
        let scratch = LightningDisplayRect {
            x: 0,
            y: 0,
            width: destination.width,
            height: destination.height,
        };
        if let Some(slice) = staging
            && !self.upload_source(slice, destination, pixels)
        {
            return (LightningGdiGpuResult::Lost, 0);
        }
        if source_flags == LIGHTNING_GDI_ROP_SOURCE_SCREEN {
            unsafe {
                blit(
                    origin.framebuffer,
                    self.source.framebuffer,
                    LightningDisplayRect {
                        x: source_x,
                        y: source_y,
                        width: destination.width,
                        height: destination.height,
                    },
                    scratch,
                );
            }
        }
        let mut params = RasterParameters {
            operation: RasterOperation::Rop3,
            table,
            pattern,
            ..RasterParameters::default()
        };
        if rop3_uses_source(table) {
            params.inputs |= RASTER_INPUT_SOURCE;
        }
        if rop3_uses_destination(table) {
            params.inputs |= RASTER_INPUT_DESTINATION;
            unsafe {
                blit(target.framebuffer, self.destination.framebuffer, destination, scratch);
            }
        }
        unsafe { self.draw_raster(target, destination, clips, &params) };
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            if let Some(slice) = staging {
                self.commit_upload(slice, ticket);
            }
            self.diagnostics.rop3_batches = self.diagnostics.rop3_batches.saturating_add(1);
            self.diagnostics.uploaded_bytes = self
                .diagnostics
                .uploaded_bytes
                .saturating_add(pixels.len() as u64);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn raster(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        raster: &LightningGdiRasterOperands,
        payload: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let (Some(target), Some(origin)) =
            (self.surface_image(sel.target), self.surface_image(sel.source))
        else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if (sel.source != 0 && raster.source_kind != LIGHTNING_GDI_ROP_SOURCE_SCREEN)
            || payload.len() > LIGHTNING_GDI_MAX_PIXEL_BYTES as usize
            || !validate_clip_batch(target.width, target.height, destination, clips)
            || !validate_raster_inputs(
                target.width,
                target.height,
                destination,
                raster,
                payload.len() as u32,
                origin.width,
                origin.height,
            )
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let source_view = if raster.source_kind != LIGHTNING_GDI_ROP_SOURCE_NONE {
            match raster_source_view(raster, origin.width, origin.height) {
                Some(v) => v,
                None => return (LightningGdiGpuResult::Invalid, 0),
            }
        } else {
            Default::default()
        };
        if raster.pattern_width > self.maximum_texture
            || raster.pattern_height > self.maximum_texture
            || source_view.physical_width > self.maximum_texture
            || source_view.physical_height > self.maximum_texture
        {
            return (LightningGdiGpuResult::Unavailable, 0);
        }

        let mut params = RasterParameters {
            operation: RasterOperation::Raster,
            table: raster.foreground_rop,
            background: raster.background_rop,
            pattern: raster.solid_color,
            pattern_kind: raster.pattern_kind,
            mask: raster.mask_kind,
            stretch: raster.stretch_mode,
            raster_flags: raster.raster_flags,
            color_key: raster.color_key,
            mask_space: raster.mask_space,
            valid_source: source_view.valid_rect,
            ..RasterParameters::default()
        };
        let alpha_blend = (raster.raster_flags & LIGHTNING_GDI_RASTER_ALPHA_BLEND) != 0;
        let color_key = (raster.raster_flags & LIGHTNING_GDI_RASTER_COLOR_KEY) != 0;
        if alpha_blend {
            params.operation = RasterOperation::Blend;
            params.alpha = raster.constant_alpha;
            params.flags = if (raster.raster_flags & LIGHTNING_GDI_RASTER_SOURCE_ALPHA) != 0 {
                LIGHTNING_GDI_SOURCE_ALPHA
            } else {
                0
            } | if (raster.raster_flags & LIGHTNING_GDI_RASTER_SOURCE_32BPP) != 0 {
                LIGHTNING_GDI_SOURCE_32BPP
            } else {
                0
            };
        }
        if raster.stretch_mode == LIGHTNING_GDI_STRETCH_COLORONCOLOR {
            for i in 0..clips.len().max(1) {
                let clip = selected_clip(destination, clips, i);
                match raster_clip_mapping(raster, clip) {
                    Some(m) => params.mappings[i] = m,
                    None => return (LightningGdiGpuResult::Invalid, 0),
                }
            }
        }
        if raster.pattern_kind == LIGHTNING_GDI_PATTERN_TILE {
            params.pattern_width = raster.pattern_width;
            params.pattern_height = raster.pattern_height;
            let (Some(px), Some(py)) = (
                normalize_pattern_origin(raster.pattern_origin_x, raster.pattern_width),
                normalize_pattern_origin(raster.pattern_origin_y, raster.pattern_height),
            ) else {
                return (LightningGdiGpuResult::Invalid, 0);
            };
            params.pattern_x = px;
            params.pattern_y = py;
        }
        let staging = if !payload.is_empty() {
            match self.free_upload(payload.len()) {
                Some(s) => Some(s),
                None => return (LightningGdiGpuResult::Busy, 0),
            }
        } else {
            None
        };
        let grow_source = source_view.physical_width > self.source.width
            || source_view.physical_height > self.source.height;
        if grow_source && self.issued > self.completed {
            let retired = self.poll(self.issued);
            if retired != LightningGdiGpuResult::Ready {
                return (
                    if retired == LightningGdiGpuResult::Pending {
                        LightningGdiGpuResult::Busy
                    } else {
                        retired
                    },
                    0,
                );
            }
        }
        let _guard = unsafe { StateGuard::new() };
        if grow_source {
            let mut replacement = Image::default();
            unsafe { gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0) };
            let new_w = self.source.width.max(source_view.physical_width);
            let new_h = self.source.height.max(source_view.physical_height);
            if !unsafe { create_image(&mut replacement, new_w, new_h) } || !self.gl_ok() {
                unsafe { delete_image(&mut replacement) };
                self.lost = true;
                return (LightningGdiGpuResult::Lost, 0);
            }
            unsafe { delete_image(&mut self.source) };
            self.source = replacement;
        }
        let mask_width = if raster.mask_kind == LIGHTNING_GDI_MASK_MONO1 {
            raster.mask_width.div_ceil(8)
        } else {
            raster.mask_width
        };
        if raster.mask_kind != LIGHTNING_GDI_MASK_NONE
            && !self.resize_sampled(true, mask_width, raster.mask_height, GL_R8UI, GL_RED_INTEGER)
        {
            return (LightningGdiGpuResult::Lost, 0);
        }
        if raster.pattern_kind == LIGHTNING_GDI_PATTERN_TILE
            && !self.resize_sampled(
                false,
                raster.pattern_width,
                raster.pattern_height,
                GL_RGBA8,
                GL_BGRA,
            )
        {
            return (LightningGdiGpuResult::Lost, 0);
        }
        if let Some(slice) = staging {
            if !self.stage_upload(slice, payload) {
                return (LightningGdiGpuResult::Lost, 0);
            }
            unsafe {
                if raster.source_kind == LIGHTNING_GDI_ROP_SOURCE_UPLOAD {
                    Self::upload_span(
                        self.source.texture,
                        source_view.physical_width,
                        source_view.physical_height,
                        GL_BGRA,
                        0,
                        slice.offset + raster.source_offset,
                    );
                }
                if raster.mask_kind != LIGHTNING_GDI_MASK_NONE {
                    Self::upload_span(
                        self.mask.texture,
                        mask_width,
                        raster.mask_height,
                        GL_RED_INTEGER,
                        raster.mask_stride,
                        slice.offset + raster.mask_offset,
                    );
                }
                if raster.pattern_kind == LIGHTNING_GDI_PATTERN_TILE {
                    Self::upload_span(
                        self.pattern.texture,
                        raster.pattern_width,
                        raster.pattern_height,
                        GL_BGRA,
                        0,
                        slice.offset + raster.pattern_offset,
                    );
                }
            }
        }
        if !self.gl_ok() {
            return (LightningGdiGpuResult::Lost, 0);
        }
        let scratch = LightningDisplayRect {
            x: 0,
            y: 0,
            width: destination.width,
            height: destination.height,
        };
        if raster.source_kind == LIGHTNING_GDI_ROP_SOURCE_SCREEN {
            unsafe {
                blit(
                    origin.framebuffer,
                    self.source.framebuffer,
                    source_view.screen_rect,
                    source_view.valid_rect,
                );
            }
        }
        if alpha_blend
            || color_key
            || rop3_uses_source(raster.foreground_rop)
            || rop3_uses_source(raster.background_rop)
        {
            params.inputs |= RASTER_INPUT_SOURCE;
        }
        let guarded_copy = (raster.raster_flags & LIGHTNING_GDI_RASTER_GUARDED_SOURCE) != 0
            && raster.foreground_rop == 0xcc;
        if guarded_copy
            || alpha_blend
            || color_key
            || rop3_uses_destination(raster.foreground_rop)
            || rop3_uses_destination(raster.background_rop)
        {
            params.inputs |= RASTER_INPUT_DESTINATION;
            unsafe {
                blit(target.framebuffer, self.destination.framebuffer, destination, scratch);
            }
        }
        unsafe { self.draw_raster(target, destination, clips, &params) };
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            if let Some(slice) = staging {
                self.commit_upload(slice, ticket);
            }
            self.diagnostics.raster_batches = self.diagnostics.raster_batches.saturating_add(1);
            self.count_surface_use(sel);
            self.diagnostics.uploaded_bytes = self
                .diagnostics
                .uploaded_bytes
                .saturating_add(payload.len() as u64);
            if raster.mask_kind == LIGHTNING_GDI_MASK_COVERAGE8 {
                self.diagnostics.glyph_batches = self.diagnostics.glyph_batches.saturating_add(1);
            }
        }
        (submitted, ticket)
    }

    fn gradient(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        operands: &LightningGdiGradientOperands,
    ) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        let Some(target) = self.surface_image(sel.target) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if sel.source != 0
            || !validate_clip_batch(target.width, target.height, destination, clips)
            || !validate_gradient_inputs(target.width, target.height, destination, operands)
        {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let mut vertices = operands.vertices;
        if operands.mode == LIGHTNING_GDI_GRADIENT_TRIANGLE {
            let smaller = |a: &crate::types::LightningGdiGradientVertex,
                           b: &crate::types::LightningGdiGradientVertex| {
                a.y < b.y || (a.y == b.y && a.x < b.x)
            };
            if smaller(&vertices[1], &vertices[0]) {
                vertices.swap(0, 1);
            }
            if smaller(&vertices[2], &vertices[1]) {
                vertices.swap(1, 2);
                if smaller(&vertices[1], &vertices[0]) {
                    vertices.swap(0, 1);
                }
            }
        }
        let mut positions = [0 as GLint; 6];
        let mut colors = [0 as GLint; 9];
        for (i, v) in vertices.iter().enumerate() {
            positions[2 * i] = v.x;
            positions[2 * i + 1] = v.y;
            colors[3 * i] = (v.red_green & 0xffff) as GLint;
            colors[3 * i + 1] = (v.red_green >> 16) as GLint;
            colors[3 * i + 2] = v.blue as GLint;
        }
        let _guard = unsafe { StateGuard::new() };
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, target.framebuffer);
            gl::epoxy_glViewport(
                destination.x as GLint,
                destination.y as GLint,
                destination.width as GLsizei,
                destination.height as GLsizei,
            );
            gl::epoxy_glBindVertexArray(self.vao);
            gl::epoxy_glUseProgram(self.gradient_program);
            gl::epoxy_glUniform1ui(self.gradient_mode_uniform, operands.mode);
            gl::epoxy_glUniform2iv(self.gradient_positions_uniform, 3, positions.as_ptr());
            gl::epoxy_glUniform3iv(self.gradient_colors_uniform, 3, colors.as_ptr());
            gl::epoxy_glUniform2i(
                self.gradient_origin_uniform,
                operands.origin_x,
                operands.origin_y,
            );
            gl::epoxy_glUniform4i(
                self.gradient_extents_uniform,
                operands.extents.x,
                operands.extents.y,
                operands.extents.width as GLint,
                operands.extents.height as GLint,
            );
            gl::epoxy_glEnable(GL_SCISSOR_TEST);
            for i in 0..clips.len().max(1) {
                let clip = selected_clip(destination, clips, i);
                gl::epoxy_glScissor(
                    clip.x as GLint,
                    clip.y as GLint,
                    clip.width as GLsizei,
                    clip.height as GLsizei,
                );
                gl::epoxy_glDrawArrays(GL_TRIANGLES, 0, 3);
            }
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.diagnostics.gradient_batches =
                self.diagnostics.gradient_batches.saturating_add(1);
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn readback_begin(&mut self, rectangle: LightningDisplayRect) -> (LightningGdiGpuResult, u64) {
        let sel = self.take_selection();
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        if self.readback_ticket != 0 {
            return (LightningGdiGpuResult::Busy, 0);
        }
        let Some(target) = self.surface_image(sel.target) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        if sel.source != 0 || !validate_clip_batch(target.width, target.height, rectangle, &[]) {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        let Some((_, bytes)) = packed_transfer_size(rectangle.width, rectangle.height) else {
            return (LightningGdiGpuResult::Invalid, 0);
        };
        let _guard = unsafe { StateGuard::new() };
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, target.framebuffer);
            gl::epoxy_glBindBuffer(GL_PIXEL_PACK_BUFFER, self.pbo);
            gl::epoxy_glReadPixels(
                rectangle.x as GLint,
                rectangle.y as GLint,
                rectangle.width as GLsizei,
                rectangle.height as GLsizei,
                GL_BGRA,
                GL_UNSIGNED_BYTE,
                core::ptr::null_mut(),
            );
        }
        let (submitted, ticket) = self.checkpoint_inner();
        if submitted == LightningGdiGpuResult::Pending {
            self.readback_ticket = ticket;
            self.readback_bytes = bytes;
            self.count_surface_use(sel);
        }
        (submitted, ticket)
    }

    fn readback_copy(&mut self, ticket: u64, output: &mut [u8]) -> LightningGdiGpuResult {
        if ticket == 0 || ticket != self.readback_ticket || output.len() < self.readback_bytes as usize
        {
            return LightningGdiGpuResult::Invalid;
        }
        let completion = self.poll(ticket);
        if completion != LightningGdiGpuResult::Ready {
            return completion;
        }
        let _guard = unsafe { StateGuard::new() };
        unsafe {
            gl::epoxy_glBindBuffer(GL_PIXEL_PACK_BUFFER, self.pbo);
            let mapped = gl::epoxy_glMapBufferRange(
                GL_PIXEL_PACK_BUFFER,
                0,
                self.readback_bytes as GLsizeiptr,
                GL_MAP_READ_BIT,
            );
            if mapped.is_null() {
                self.lost = true;
                return LightningGdiGpuResult::Lost;
            }
            core::ptr::copy_nonoverlapping(
                mapped.cast::<u8>(),
                output.as_mut_ptr(),
                self.readback_bytes as usize,
            );
            if gl::epoxy_glUnmapBuffer(GL_PIXEL_PACK_BUFFER) == 0 || !self.gl_ok() {
                self.lost = true;
                return LightningGdiGpuResult::Lost;
            }
        }
        self.diagnostics.readback_bytes = self
            .diagnostics
            .readback_bytes
            .saturating_add(self.readback_bytes as u64);
        self.readback_ticket = 0;
        self.readback_bytes = 0;
        LightningGdiGpuResult::Ready
    }

    fn checkpoint(&mut self) -> (LightningGdiGpuResult, u64) {
        let status = self.ready();
        if status != LightningGdiGpuResult::Ready {
            return (status, 0);
        }
        self.checkpoint_inner()
    }

    fn poll(&mut self, ticket: u64) -> LightningGdiGpuResult {
        if ticket == 0 || ticket > self.issued {
            return LightningGdiGpuResult::Invalid;
        }
        if self.lost {
            return LightningGdiGpuResult::Lost;
        }
        if !self.current() {
            return LightningGdiGpuResult::Unavailable;
        }
        if ticket <= self.completed {
            return LightningGdiGpuResult::Ready;
        }
        let Some(selected) = self.fences.iter().find(|f| f.ticket == ticket) else {
            self.lost = true;
            return LightningGdiGpuResult::Lost;
        };
        if selected.object.is_null() {
            self.lost = true;
            return LightningGdiGpuResult::Lost;
        }
        let result = unsafe { gl::epoxy_glClientWaitSync(selected.object, 0, 0) };
        if result == GL_TIMEOUT_EXPIRED {
            return LightningGdiGpuResult::Pending;
        }
        if result != GL_ALREADY_SIGNALED && result != GL_CONDITION_SATISFIED {
            self.lost = true;
            return LightningGdiGpuResult::Lost;
        }
        self.completed = ticket;
        self.diagnostics.observed_fence = ticket;
        for fence in &mut self.fences {
            if !fence.object.is_null() && fence.ticket <= ticket {
                unsafe { gl::epoxy_glDeleteSync(fence.object) };
                *fence = Fence::default();
            }
        }
        if self.gl_ok() {
            LightningGdiGpuResult::Ready
        } else {
            LightningGdiGpuResult::Lost
        }
    }

    fn reset(&mut self) -> LightningGdiGpuResult {
        if self.context == EGL_NO_CONTEXT {
            return LightningGdiGpuResult::Ready;
        }
        if self.lost {
            return LightningGdiGpuResult::Lost;
        }
        if !self.current() {
            return LightningGdiGpuResult::Unavailable;
        }
        if self.issued != self.completed {
            let status = self.poll(self.issued);
            if status != LightningGdiGpuResult::Ready {
                return if status == LightningGdiGpuResult::Pending {
                    LightningGdiGpuResult::Busy
                } else {
                    status
                };
            }
        }
        {
            let _guard = unsafe { StateGuard::new() };
            unsafe {
                delete_image(&mut self.canvas);
                delete_image(&mut self.source);
                delete_image(&mut self.destination);
                for s in &mut self.surfaces {
                    delete_image(s);
                }
                if self.mask.texture != 0 {
                    gl::epoxy_glDeleteTextures(1, &self.mask.texture);
                }
                if self.pattern.texture != 0 {
                    gl::epoxy_glDeleteTextures(1, &self.pattern.texture);
                }
                if self.pbo != 0 {
                    gl::epoxy_glDeleteBuffers(1, &self.pbo);
                }
                for slot in &self.uploads {
                    if slot.object != 0 {
                        gl::epoxy_glDeleteBuffers(1, &slot.object);
                    }
                }
                if self.vao != 0 {
                    gl::epoxy_glDeleteVertexArrays(1, &self.vao);
                }
                if self.program != 0 {
                    gl::epoxy_glDeleteProgram(self.program);
                }
                if self.gradient_program != 0 {
                    gl::epoxy_glDeleteProgram(self.gradient_program);
                }
            }
        }
        let mut diagnostics = self.diagnostics;
        diagnostics.surface_live = 0;
        diagnostics.surface_bytes = 0;
        let lookup = self.external_lookup;
        let opaque = self.external_opaque;
        *self = Self::new();
        self.diagnostics = diagnostics;
        self.external_lookup = lookup;
        self.external_opaque = opaque;
        LightningGdiGpuResult::Ready
    }

    fn diagnostics(&self) -> LightningGdiGpuDiagnostics {
        self.diagnostics
    }
}

// ── C ABI exports (`include/hw/lightning/lightning-gdi-host.h`) ─────────────

#[unsafe(no_mangle)]
pub extern "C" fn lightning_gdi_gpu_new() -> *mut LightningGdiGpu {
    Box::into_raw(Box::new(LightningGdiGpu::new()))
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_set_external_lookup(
    gpu: *mut LightningGdiGpu,
    lookup: LightningGdiExternalLookup,
    opaque: *mut c_void,
) {
    if let Some(g) = unsafe { gpu.as_mut() } {
        g.set_external_lookup(lookup, opaque);
    }
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_external_available(gpu: *const LightningGdiGpu) -> bool {
    unsafe { gpu.as_ref() }.is_some_and(LightningGdiGpu::external_available)
}

/// # Safety
/// `diagnostics` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_context_hardware(
    diagnostics: *mut LightningGdiGpuDiagnostics,
) -> bool {
    let Some(diag) = (unsafe { diagnostics.as_mut() }) else {
        return false;
    };
    context_hardware(diag)
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_initialize(
    gpu: *mut LightningGdiGpu,
    width: u32,
    height: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let (res, tick) = g.initialize(width, height);
    *t = tick;
    res
}

/// # Safety
/// `clips` must be readable for `clip_count` items when `clip_count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_fill(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    bgra: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if clip_count != 0 && clips.is_null() {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let (res, tick) = g.fill(destination, slice, bgra);
    *t = tick;
    res
}

/// # Safety
/// `clips` must be readable for `clip_count` items when `clip_count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_copy(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    source_x: u32,
    source_y: u32,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if clip_count != 0 && clips.is_null() {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let (res, tick) = g.copy(destination, source_x, source_y, slice);
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_external_image(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    source_x: u32,
    source_y: u32,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    image: *const LightningGdiExternalImage,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let Some(img) = (unsafe { image.as_ref() }) else {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    };
    if clip_count != 0 && clips.is_null() {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let (res, tick) = g.external_image(destination, source_x, source_y, slice, img);
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_upload(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    pixels: *const u8,
    pixel_bytes: usize,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if pixels.is_null() || (clip_count != 0 && clips.is_null()) {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let clip_slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let px = unsafe { core::slice::from_raw_parts(pixels, pixel_bytes) };
    let (res, tick) = g.upload(destination, clip_slice, px);
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lightning_gdi_gpu_blend(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    pixels: *const u8,
    pixel_bytes: usize,
    constant_alpha: u32,
    flags: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if pixels.is_null() || (clip_count != 0 && clips.is_null()) {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let clip_slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let px = unsafe { core::slice::from_raw_parts(pixels, pixel_bytes) };
    let (res, tick) = g.blend(destination, clip_slice, px, constant_alpha, flags);
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lightning_gdi_gpu_rop3(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    source_x: u32,
    source_y: u32,
    pixels: *const u8,
    pixel_bytes: usize,
    source_flags: u32,
    pattern_bgra: u32,
    table: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if (clip_count != 0 && clips.is_null())
        || (source_flags == LIGHTNING_GDI_ROP_SOURCE_UPLOAD && pixels.is_null())
        || (pixel_bytes != 0 && pixels.is_null())
    {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let clip_slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let px = if pixel_bytes == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(pixels, pixel_bytes) }
    };
    let (res, tick) = g.rop3(
        destination,
        clip_slice,
        source_x,
        source_y,
        px,
        source_flags,
        pattern_bgra,
        table,
    );
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lightning_gdi_gpu_raster(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    operands: *const LightningGdiRasterOperands,
    payload: *const u8,
    payload_bytes: usize,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let Some(op) = (unsafe { operands.as_ref() }) else {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    };
    if (clip_count != 0 && clips.is_null()) || (payload_bytes != 0 && payload.is_null()) {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let clip_slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let data = if payload_bytes == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(payload, payload_bytes) }
    };
    let (res, tick) = g.raster(destination, clip_slice, op, data);
    *t = tick;
    res
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_gradient(
    gpu: *mut LightningGdiGpu,
    destination: LightningDisplayRect,
    clips: *const LightningDisplayRect,
    clip_count: u32,
    operands: *const LightningGdiGradientOperands,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let Some(op) = (unsafe { operands.as_ref() }) else {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    };
    if clip_count != 0 && clips.is_null() {
        g.take_selection();
        return LightningGdiGpuResult::Invalid;
    }
    let clip_slice = if clip_count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(clips, clip_count as usize) }
    };
    let (res, tick) = g.gradient(destination, clip_slice, op);
    *t = tick;
    res
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_select(
    gpu: *mut LightningGdiGpu,
    target: u32,
    source: u32,
) -> bool {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return false;
    };
    g.select(target, source)
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_surface_create(
    gpu: *mut LightningGdiGpu,
    surface: u32,
    width: u32,
    height: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let (res, tick) = g.surface_create(surface, width, height);
    *t = tick;
    res
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_surface_destroy(
    gpu: *mut LightningGdiGpu,
    surface: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let (res, tick) = g.surface_destroy(surface);
    *t = tick;
    res
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_poll(
    gpu: *mut LightningGdiGpu,
    ticket: u64,
) -> LightningGdiGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    g.poll(ticket)
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_checkpoint(
    gpu: *mut LightningGdiGpu,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let (res, tick) = g.checkpoint();
    *t = tick;
    res
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_readback_begin(
    gpu: *mut LightningGdiGpu,
    rectangle: LightningDisplayRect,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        if let Some(g) = unsafe { gpu.as_mut() } {
            g.take_selection();
        }
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    let (res, tick) = g.readback_begin(rectangle);
    *t = tick;
    res
}

/// # Safety
/// `output` must be writable for `capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_readback_copy(
    gpu: *mut LightningGdiGpu,
    ticket: u64,
    output: *mut u8,
    capacity: usize,
) -> LightningGdiGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    if output.is_null() {
        return LightningGdiGpuResult::Invalid;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(output, capacity) };
    g.readback_copy(ticket, out)
}

/// # Safety
/// `gpu` and `image` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_image(
    gpu: *const LightningGdiGpu,
    image: *mut LightningGdiGpuImage,
) -> bool {
    let (Some(g), Some(out)) = (unsafe { gpu.as_ref() }, unsafe { image.as_mut() }) else {
        return false;
    };
    let Some(img) = g.image() else {
        return false;
    };
    *out = img;
    true
}

/// # Safety
/// `gpu` and `ticket` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_copy_for_publication(
    gpu: *mut LightningGdiGpu,
    framebuffer: u32,
    width: u32,
    height: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let full = LightningDisplayRect {
        x: 0,
        y: 0,
        width,
        height,
    };
    unsafe {
        lightning_gdi_gpu_copy_regions_for_publication(gpu, framebuffer, width, height, &full, 1, ticket)
    }
}

/// # Safety
/// `rectangles` must be readable for `count` items when `count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_copy_regions_for_publication(
    gpu: *mut LightningGdiGpu,
    framebuffer: u32,
    width: u32,
    height: u32,
    rectangles: *const LightningDisplayRect,
    count: u32,
    ticket: *mut u64,
) -> LightningGdiGpuResult {
    let (Some(g), Some(t)) = (unsafe { gpu.as_mut() }, unsafe { ticket.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    *t = 0;
    if count == 0 || rectangles.is_null() {
        return LightningGdiGpuResult::Invalid;
    }
    let slice = unsafe { core::slice::from_raw_parts(rectangles, count as usize) };
    let (res, tick) = g.copy_regions_for_publication(framebuffer, width, height, slice);
    *t = tick;
    res
}

/// # Safety
/// `gpu` and `diagnostics` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_diagnostics(
    gpu: *const LightningGdiGpu,
    diagnostics: *mut LightningGdiGpuDiagnostics,
) -> bool {
    let (Some(g), Some(out)) = (unsafe { gpu.as_ref() }, unsafe { diagnostics.as_mut() }) else {
        return false;
    };
    *out = g.diagnostics();
    true
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_reset(
    gpu: *mut LightningGdiGpu,
) -> LightningGdiGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    g.reset()
}

/// # Safety
/// `gpu` must be null or returned by `lightning_gdi_gpu_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_release(
    gpu: *mut LightningGdiGpu,
) -> LightningGdiGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    let res = g.reset();
    if res == LightningGdiGpuResult::Ready {
        unsafe { drop(Box::from_raw(gpu)) };
    }
    res
}

/// # Safety
/// `gpu` must be null or returned by `lightning_gdi_gpu_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_gpu_forget_after_context_destroy(
    gpu: *mut LightningGdiGpu,
) {
    if !gpu.is_null() {
        unsafe { drop(Box::from_raw(gpu)) };
    }
}
