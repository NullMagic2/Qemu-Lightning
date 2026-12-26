//! Module: lightning.display.cursor_gpu
//! Purpose: Context-owned OpenGL cursor overlay with premultiplied bicubic scaling and fences.
//! Created: 2026-12-25

use crate::cursor_policy::{OverlayInput, OverlayPlacement, overlay_placement};
use crate::gdi_gpu::context_hardware;
use crate::gl::{
    self, EGL_NO_CONTEXT, EGLContext, GL_ALREADY_SIGNALED, GL_BLEND, GL_CLAMP_TO_EDGE,
    GL_COMPILE_STATUS, GL_CONDITION_SATISFIED, GL_DRAW_FRAMEBUFFER, GL_FALSE, GL_FLOAT,
    GL_FRAGMENT_SHADER, GL_FUNC_ADD, GL_LINEAR, GL_LINK_STATUS, GL_NO_ERROR, GL_ONE,
    GL_ONE_MINUS_SRC_ALPHA, GL_RGBA, GL_RGBA16F, GL_SYNC_GPU_COMMANDS_COMPLETE, GL_TEXTURE_2D,
    GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_WRAP_S, GL_TEXTURE_WRAP_T,
    GL_TIMEOUT_EXPIRED, GL_TRIANGLE_STRIP, GL_TRUE, GL_VERTEX_SHADER, GLenum, GLint, GLsizei,
    GLsync, GLuint, StateGuard,
};
use crate::types::{
    LIGHTNING_CURSOR_GPU_FAILURE_ALLOCATION, LIGHTNING_CURSOR_GPU_FAILURE_CONTEXT_MISMATCH,
    LIGHTNING_CURSOR_GPU_FAILURE_DRAW_OR_FENCE, LIGHTNING_CURSOR_GPU_FAILURE_HARDWARE_CONTEXT,
    LIGHTNING_CURSOR_GPU_FAILURE_NONE, LIGHTNING_CURSOR_GPU_FAILURE_PROGRAM_LINK,
    LIGHTNING_CURSOR_GPU_FAILURE_SHADER_COMPILE, LIGHTNING_CURSOR_GPU_FAILURE_UNIFORMS,
    LIGHTNING_CURSOR_GPU_FAILURE_UPLOAD, LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION,
    LightningCursorGpuDiagnostics, LightningCursorGpuPublication, LightningCursorGpuRect,
    LightningCursorGpuResult, LightningCursorGpuViewport, LightningGdiGpuDiagnostics,
};
use core::ffi::{CStr, c_void};

const MAXIMUM_PIXELS: usize =
    (LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION * LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION) as usize;

const VERTEX_SOURCE: &CStr = c"#version 330 core
uniform vec4 destination;
uniform vec4 source_uv;
out vec2 uv;
void main() {
    vec2 p = vec2(gl_VertexID & 1, (gl_VertexID >> 1) & 1);
    gl_Position = vec4(mix(destination.xy, destination.zw, p), 0.0, 1.0);
    uv = mix(source_uv.xy, source_uv.zw, p);
}
";

const FRAGMENT_SOURCE: &CStr = c"#version 330 core
uniform sampler2D cursor_pixels;
uniform bool enlarge;
in vec2 uv;
layout(location=0) out vec4 color;
vec4 cubic_weights(float t) {
    float t2 = t * t, t3 = t2 * t;
    return vec4(-0.5*t + t2 - 0.5*t3, 1.0 - 2.5*t2 + 1.5*t3,
                0.5*t + 2.0*t2 - 1.5*t3, -0.5*t2 + 0.5*t3);
}
vec4 pixel(ivec2 p, ivec2 size) {
    return texelFetch(cursor_pixels, clamp(p, ivec2(0), size - 1), 0);
}
void main() {
    if (!enlarge) { color = texture(cursor_pixels, uv); return; }
    ivec2 size = textureSize(cursor_pixels, 0);
    vec2 p = uv * vec2(size) - 0.5;
    ivec2 base = ivec2(floor(p));
    vec4 wx = cubic_weights(fract(p.x)), wy = cubic_weights(fract(p.y));
    vec4 value = vec4(0);
    for (int y = 0; y < 4; ++y)
        for (int x = 0; x < 4; ++x)
            value += pixel(base + ivec2(x - 1, y - 1), size) * wx[x] * wy[y];
    vec4 a = pixel(base, size), b = pixel(base + ivec2(1, 0), size);
    vec4 c = pixel(base + ivec2(0, 1), size), d = pixel(base + ivec2(1, 1), size);
    color = clamp(value, min(min(a,b),min(c,d)), max(max(a,b),max(c,d)));
    color.rgb = clamp(color.rgb, vec3(0), vec3(color.a));
}
";

unsafe fn compile(kind: GLenum, source: &CStr) -> GLuint {
    let shader = unsafe { gl::epoxy_glCreateShader(kind) };
    let mut compiled: GLint = GL_FALSE as GLint;
    if shader != 0 {
        let ptr = source.as_ptr();
        unsafe {
            gl::epoxy_glShaderSource(shader, 1, &ptr, core::ptr::null());
            gl::epoxy_glCompileShader(shader);
            gl::epoxy_glGetShaderiv(shader, GL_COMPILE_STATUS, &mut compiled);
        }
    }
    if compiled != GL_TRUE as GLint {
        unsafe { gl::epoxy_glDeleteShader(shader) };
        return 0;
    }
    shader
}

pub struct LightningCursorGpu {
    context: EGLContext,
    texture: GLuint,
    program: GLuint,
    vao: GLuint,
    destination: GLint,
    source_uv: GLint,
    enlarge: GLint,
    pixels: [u32; MAXIMUM_PIXELS],
    width: u32,
    height: u32,
    hot_x: u32,
    hot_y: u32,
    hotspot_x: i32,
    hotspot_y: i32,
    receipt: u64,
    epoch: u64,
    completed_epoch: u64,
    fence_epoch: u64,
    frame_epoch: u64,
    fence: GLsync,
    visible: bool,
    published: bool,
    frame_drawn: bool,
    frame_visible: bool,
    had_visible_frame: bool,
    lost: bool,
    frame_x: i32,
    frame_y: i32,
    published_x: i32,
    published_y: i32,
    frame_enabled: bool,
    published_enabled: bool,
    frame_placement: OverlayPlacement,
    published_placement: OverlayPlacement,
    diagnostics: LightningCursorGpuDiagnostics,
}

impl Default for LightningCursorGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningCursorGpu {
    pub fn new() -> Self {
        Self {
            context: EGL_NO_CONTEXT,
            texture: 0,
            program: 0,
            vao: 0,
            destination: -1,
            source_uv: -1,
            enlarge: -1,
            pixels: [0; MAXIMUM_PIXELS],
            width: 0,
            height: 0,
            hot_x: 0,
            hot_y: 0,
            hotspot_x: 0,
            hotspot_y: 0,
            receipt: 0,
            epoch: 1,
            completed_epoch: 1,
            fence_epoch: 0,
            frame_epoch: 0,
            fence: core::ptr::null_mut(),
            visible: false,
            published: false,
            frame_drawn: false,
            frame_visible: false,
            had_visible_frame: false,
            lost: false,
            frame_x: 0,
            frame_y: 0,
            published_x: 0,
            published_y: 0,
            frame_enabled: false,
            published_enabled: false,
            frame_placement: OverlayPlacement::default(),
            published_placement: OverlayPlacement::default(),
            diagnostics: LightningCursorGpuDiagnostics::default(),
        }
    }

    fn current(&self) -> bool {
        self.context != EGL_NO_CONTEXT
            && unsafe { gl::epoxy_eglGetCurrentContext() } == self.context
    }

    fn healthy(&mut self) -> bool {
        let error = unsafe { gl::epoxy_glGetError() };
        if error != GL_NO_ERROR {
            self.diagnostics.gl_error = error;
            if self.diagnostics.failure_stage == LIGHTNING_CURSOR_GPU_FAILURE_NONE {
                self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_DRAW_OR_FENCE;
            }
            self.lost = true;
        }
        !self.lost
    }

    fn initialize(&mut self) -> bool {
        let mut identity = LightningGdiGpuDiagnostics::default();
        self.diagnostics.egl_context = unsafe { gl::epoxy_eglGetCurrentContext() } != EGL_NO_CONTEXT;
        if self.diagnostics.egl_context {
            self.diagnostics.desktop_gl = unsafe { gl::epoxy_is_desktop_gl() };
            self.diagnostics.gl_version = unsafe { gl::epoxy_gl_version() } as u32;
            self.diagnostics.preexisting_gl_error = unsafe { gl::drain_preexisting_errors() };
        }
        self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_HARDWARE_CONTEXT;
        if !context_hardware(&mut identity) {
            self.diagnostics.renderer = identity.renderer;
            self.diagnostics.egl_error = unsafe { gl::epoxy_eglGetError() } as u32;
            return false;
        }
        self.diagnostics.renderer = identity.renderer;
        self.context = unsafe { gl::epoxy_eglGetCurrentContext() };
        let _guard = unsafe { StateGuard::new() };
        self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_SHADER_COMPILE;
        let vertex = unsafe { compile(GL_VERTEX_SHADER, VERTEX_SOURCE) };
        let fragment = unsafe { compile(GL_FRAGMENT_SHADER, FRAGMENT_SOURCE) };
        if vertex == 0 || fragment == 0 {
            unsafe {
                gl::epoxy_glDeleteShader(vertex);
                gl::epoxy_glDeleteShader(fragment);
            }
            return false;
        }
        let mut linked: GLint = GL_FALSE as GLint;
        unsafe {
            self.program = gl::epoxy_glCreateProgram();
            gl::epoxy_glAttachShader(self.program, vertex);
            gl::epoxy_glAttachShader(self.program, fragment);
            gl::epoxy_glLinkProgram(self.program);
            gl::epoxy_glDeleteShader(vertex);
            gl::epoxy_glDeleteShader(fragment);
            gl::epoxy_glGetProgramiv(self.program, GL_LINK_STATUS, &mut linked);
        }
        if linked != GL_TRUE as GLint {
            self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_PROGRAM_LINK;
            return false;
        }
        self.destination =
            unsafe { gl::epoxy_glGetUniformLocation(self.program, c"destination".as_ptr()) };
        self.source_uv =
            unsafe { gl::epoxy_glGetUniformLocation(self.program, c"source_uv".as_ptr()) };
        self.enlarge =
            unsafe { gl::epoxy_glGetUniformLocation(self.program, c"enlarge".as_ptr()) };
        let sampler =
            unsafe { gl::epoxy_glGetUniformLocation(self.program, c"cursor_pixels".as_ptr()) };
        if self.destination < 0 || self.source_uv < 0 || self.enlarge < 0 || sampler < 0 {
            self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_UNIFORMS;
            return false;
        }
        unsafe {
            gl::epoxy_glUseProgram(self.program);
            gl::epoxy_glUniform1i(sampler, 0);
            gl::epoxy_glGenVertexArrays(1, &mut self.vao);
            gl::epoxy_glGenTextures(1, &mut self.texture);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.texture);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        }
        self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_ALLOCATION;
        let ready = self.texture != 0 && self.vao != 0 && self.healthy();
        if ready {
            self.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_NONE;
        }
        ready
    }

    fn advance(&mut self) -> bool {
        if self.epoch == u64::MAX {
            self.lost = true;
            return false;
        }
        self.epoch += 1;
        self.published = false;
        if !self.fence.is_null() {
            unsafe { gl::epoxy_glDeleteSync(self.fence) };
            self.fence = core::ptr::null_mut();
        }
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_cursor_gpu_new() -> *mut LightningCursorGpu {
    Box::into_raw(Box::new(LightningCursorGpu::new()))
}

/// # Safety
/// `pixels` must be readable for `count` u32s when `visible` is true.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lightning_cursor_gpu_prepare(
    gpu: *mut LightningCursorGpu,
    receipt: u64,
    visible: bool,
    width: u32,
    height: u32,
    hot_x: u32,
    hot_y: u32,
    pixels: *const u32,
    count: usize,
) -> LightningCursorGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningCursorGpuResult::Rejected;
    };
    if receipt == 0 {
        return LightningCursorGpuResult::Rejected;
    }
    if !visible && !g.had_visible_frame && !g.frame_drawn {
        g.visible = false;
        g.receipt = receipt;
        g.completed_epoch = g.epoch;
        g.diagnostics.visible = false;
        return LightningCursorGpuResult::Ready;
    }
    if g.lost {
        return LightningCursorGpuResult::Lost;
    }
    if visible
        && (pixels.is_null()
            || width == 0
            || height == 0
            || width > LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION
            || height > LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION
            || hot_x >= width
            || hot_y >= height
            || count != width as usize * height as usize)
    {
        return LightningCursorGpuResult::Rejected;
    }
    if g.context == EGL_NO_CONTEXT {
        if !visible {
            g.receipt = receipt;
            return LightningCursorGpuResult::Ready;
        }
        if !g.initialize() {
            g.lost = g.context != EGL_NO_CONTEXT;
            return LightningCursorGpuResult::Rejected;
        }
    }
    if !g.current() {
        g.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_CONTEXT_MISMATCH;
        return LightningCursorGpuResult::Lost;
    }
    let pixel_slice = if visible {
        unsafe { core::slice::from_raw_parts(pixels, count) }
    } else {
        &[]
    };
    let shape_changed = visible
        && (width != g.width
            || height != g.height
            || hot_x != g.hot_x
            || hot_y != g.hot_y
            || pixel_slice != &g.pixels[..count]);
    let changed = shape_changed || g.visible != visible;
    g.receipt = receipt;

    if changed {
        if !g.advance() {
            return LightningCursorGpuResult::Lost;
        }
        if shape_changed {
            let _guard = unsafe { StateGuard::new() };
            let mut filtered = vec![0.0f32; count * 4];
            for (i, &px) in pixel_slice.iter().enumerate() {
                let alpha = (px >> 24) as f32 / 255.0;
                filtered[i * 4] = ((px >> 16) & 255) as f32 / 255.0 * alpha;
                filtered[i * 4 + 1] = ((px >> 8) & 255) as f32 / 255.0 * alpha;
                filtered[i * 4 + 2] = (px & 255) as f32 / 255.0 * alpha;
                filtered[i * 4 + 3] = alpha;
            }
            unsafe {
                gl::epoxy_glBindTexture(GL_TEXTURE_2D, g.texture);
                gl::epoxy_glTexImage2D(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA16F,
                    width as GLsizei,
                    height as GLsizei,
                    0,
                    GL_RGBA,
                    GL_FLOAT,
                    filtered.as_ptr().cast::<c_void>(),
                );
            }
            if !g.healthy() {
                g.diagnostics.failure_stage = LIGHTNING_CURSOR_GPU_FAILURE_UPLOAD;
                return LightningCursorGpuResult::Lost;
            }
            g.pixels[..count].copy_from_slice(pixel_slice);
            g.width = width;
            g.height = height;
            g.hot_x = hot_x;
            g.hot_y = hot_y;
            g.diagnostics.uploads = g.diagnostics.uploads.saturating_add(1);
        }
        g.visible = visible;
        if !visible && !g.had_visible_frame && !g.frame_drawn {
            g.completed_epoch = g.epoch;
        }
    }
    unsafe { lightning_cursor_gpu_poll(gpu) }
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_move(
    gpu: *mut LightningCursorGpu,
    x: i32,
    y: i32,
) {
    if let Some(g) = unsafe { gpu.as_mut() }
        && (g.hotspot_x != x || g.hotspot_y != y)
    {
        g.hotspot_x = x;
        g.hotspot_y = y;
        g.diagnostics.moves = g.diagnostics.moves.saturating_add(1);
    }
}

/// # Safety
/// `gpu` and `viewport` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_draw(
    gpu: *mut LightningCursorGpu,
    framebuffer: u32,
    viewport: *const LightningCursorGpuViewport,
) -> bool {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return true;
    };
    let Some(vp) = (unsafe { viewport.as_ref() }) else {
        return false;
    };
    if g.lost || !g.current() || g.frame_drawn {
        return false;
    }
    let placement = if g.visible {
        let input = OverlayInput {
            hotspot_x: g.hotspot_x,
            hotspot_y: g.hotspot_y,
            shape_width: g.width,
            shape_height: g.height,
            hot_x: g.hot_x,
            hot_y: g.hot_y,
            canvas_width: vp.canvas_width,
            canvas_height: vp.canvas_height,
            widget_width: vp.widget_width,
            widget_height: vp.widget_height,
            device_scale: vp.device_scale,
            scale_x: vp.scale_x,
            scale_y: vp.scale_y,
            texture_top_at_v0: true,
        };
        match overlay_placement(&input) {
            Some(p) => p,
            None => {
                g.lost = true;
                return false;
            }
        }
    } else {
        OverlayPlacement::default()
    };

    g.frame_drawn = true;
    g.frame_epoch = g.epoch;
    g.frame_visible = placement.visible;
    g.frame_placement = placement;
    g.frame_enabled = g.visible;
    g.frame_x = g.hotspot_x;
    g.frame_y = g.hotspot_y;

    if placement.visible {
        let _guard = unsafe { StateGuard::new() };
        let width = placement.framebuffer_width as f64;
        let height = placement.framebuffer_height as f64;
        let scale_x = vp.scale_x * vp.device_scale as f64;
        let scale_y = vp.scale_y * vp.device_scale as f64;
        let enlarge = i32::from(scale_x >= 1.0 && scale_y >= 1.0 && (scale_x > 1.0 || scale_y > 1.0));
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, framebuffer);
            gl::epoxy_glViewport(
                0,
                0,
                placement.framebuffer_width as GLsizei,
                placement.framebuffer_height as GLsizei,
            );
            gl::epoxy_glUseProgram(g.program);
            gl::epoxy_glBindVertexArray(g.vao);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, g.texture);
            gl::epoxy_glUniform1i(g.enlarge, enlarge);
            gl::epoxy_glUniform4f(
                g.destination,
                (2.0 * placement.x0 / width - 1.0) as f32,
                (2.0 * placement.y0 / height - 1.0) as f32,
                (2.0 * placement.x1 / width - 1.0) as f32,
                (2.0 * placement.y1 / height - 1.0) as f32,
            );
            gl::epoxy_glUniform4f(
                g.source_uv,
                placement.u0 as f32,
                placement.v0 as f32,
                placement.u1 as f32,
                placement.v1 as f32,
            );
            gl::epoxy_glEnable(GL_BLEND);
            gl::epoxy_glBlendEquation(GL_FUNC_ADD);
            gl::epoxy_glBlendFuncSeparate(
                GL_ONE,
                GL_ONE_MINUS_SRC_ALPHA,
                GL_ONE,
                GL_ONE_MINUS_SRC_ALPHA,
            );
            gl::epoxy_glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
        g.diagnostics.draws = g.diagnostics.draws.saturating_add(1);
    }

    if !g.healthy() {
        return false;
    }
    if g.completed_epoch != g.epoch && (g.fence.is_null() || g.fence_epoch != g.epoch) {
        unsafe {
            if !g.fence.is_null() {
                gl::epoxy_glDeleteSync(g.fence);
            }
            g.fence = gl::epoxy_glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
            g.fence_epoch = g.epoch;
            g.published = false;
            gl::epoxy_glFlush();
        }
        if g.fence.is_null() || !g.healthy() {
            g.lost = true;
            return false;
        }
    }
    true
}

/// # Safety
/// `gpu` and `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_published(
    gpu: *mut LightningCursorGpu,
    success: bool,
    publication: *mut LightningCursorGpuPublication,
) -> bool {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return false;
    };
    if !g.frame_drawn {
        return false;
    }
    g.frame_drawn = false;
    if !success {
        g.had_visible_frame |= g.frame_visible;
        g.lost = true;
        return false;
    }
    g.had_visible_frame = g.frame_visible;
    if g.frame_epoch == g.epoch && g.fence_epoch == g.frame_epoch {
        g.published = true;
    }
    if let Some(pub_out) = unsafe { publication.as_mut() } {
        *pub_out = LightningCursorGpuPublication {
            hotspot_x: g.frame_x,
            hotspot_y: g.frame_y,
            enabled: g.frame_enabled,
            moved: g.frame_enabled
                && (!g.published_enabled
                    || g.published_x != g.frame_x
                    || g.published_y != g.frame_y),
        };
    }
    g.published_x = g.frame_x;
    g.published_y = g.frame_y;
    g.published_enabled = g.frame_enabled;
    g.published_placement = g.frame_placement;
    true
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_poll(
    gpu: *mut LightningCursorGpu,
) -> LightningCursorGpuResult {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return LightningCursorGpuResult::Lost;
    };
    if g.lost {
        return LightningCursorGpuResult::Lost;
    }
    if g.completed_epoch == g.epoch {
        return LightningCursorGpuResult::Ready;
    }
    if !g.current() {
        return LightningCursorGpuResult::Lost;
    }
    if g.fence.is_null() || !g.published {
        return LightningCursorGpuResult::Pending;
    }
    let wait = unsafe { gl::epoxy_glClientWaitSync(g.fence, 0, 0) };
    if wait == GL_ALREADY_SIGNALED || wait == GL_CONDITION_SATISFIED {
        unsafe { gl::epoxy_glDeleteSync(g.fence) };
        g.fence = core::ptr::null_mut();
        g.completed_epoch = g.fence_epoch;
        g.diagnostics.visible = g.visible;
        g.diagnostics.completed_receipts = g.diagnostics.completed_receipts.saturating_add(1);
        return if g.healthy() {
            LightningCursorGpuResult::Ready
        } else {
            LightningCursorGpuResult::Lost
        };
    }
    if wait == GL_TIMEOUT_EXPIRED {
        return LightningCursorGpuResult::Pending;
    }
    g.lost = true;
    LightningCursorGpuResult::Lost
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_detached(gpu: *mut LightningCursorGpu) {
    if let Some(g) = unsafe { gpu.as_mut() } {
        if g.epoch == u64::MAX {
            g.lost = true;
        } else {
            g.epoch += 1;
        }
        g.published = false;
        g.had_visible_frame = false;
        g.published_enabled = false;
        g.published_placement = OverlayPlacement::default();
        g.frame_drawn = false;
        if !g.visible {
            g.completed_epoch = g.epoch;
            g.diagnostics.visible = false;
        }
    }
}

/// # Safety
/// `gpu` and `result` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_diagnostics(
    gpu: *const LightningCursorGpu,
    result: *mut LightningCursorGpuDiagnostics,
) -> bool {
    let (Some(g), Some(out)) = (unsafe { gpu.as_ref() }, unsafe { result.as_mut() }) else {
        return false;
    };
    *out = g.diagnostics;
    true
}

/// # Safety
/// `rectangles` must be writable for 2 items; `count` must be non-null writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_damage(
    gpu: *const LightningCursorGpu,
    viewport: *const LightningCursorGpuViewport,
    rectangles: *mut LightningCursorGpuRect,
    count: *mut u32,
) -> bool {
    let (Some(vp), Some(cnt)) = (unsafe { viewport.as_ref() }, unsafe { count.as_mut() }) else {
        return false;
    };
    if rectangles.is_null()
        || vp.widget_width == 0
        || vp.widget_height == 0
        || vp.device_scale == 0
        || vp.widget_width as u64 * vp.device_scale as u64 > i32::MAX as u64
        || vp.widget_height as u64 * vp.device_scale as u64 > i32::MAX as u64
    {
        return false;
    }
    *cnt = 0;
    let Some(g) = (unsafe { gpu.as_ref() }) else {
        return true;
    };
    if g.lost || g.frame_drawn {
        return false;
    }
    let width = vp.widget_width * vp.device_scale;
    let height = vp.widget_height * vp.device_scale;
    let rects = unsafe { core::slice::from_raw_parts_mut(rectangles, 2) };
    let mut append = |placement: OverlayPlacement| -> bool {
        if !placement.visible {
            return true;
        }
        if placement.framebuffer_width != width
            || placement.framebuffer_height != height
            || !(placement.x0 >= 0.0
                && placement.y0 >= 0.0
                && placement.x0 < placement.x1
                && placement.y0 < placement.y1
                && placement.x1 <= width as f64
                && placement.y1 <= height as f64)
        {
            return false;
        }
        let x0 = placement.x0.floor() as u32;
        let y0 = placement.y0.floor() as u32;
        let x1 = placement.x1.ceil() as u32;
        let y1 = placement.y1.ceil() as u32;
        rects[*cnt as usize] = LightningCursorGpuRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        };
        *cnt += 1;
        true
    };

    if g.had_visible_frame && !append(g.published_placement) {
        return false;
    }
    if g.visible {
        let input = OverlayInput {
            hotspot_x: g.hotspot_x,
            hotspot_y: g.hotspot_y,
            shape_width: g.width,
            shape_height: g.height,
            hot_x: g.hot_x,
            hot_y: g.hot_y,
            canvas_width: vp.canvas_width,
            canvas_height: vp.canvas_height,
            widget_width: vp.widget_width,
            widget_height: vp.widget_height,
            device_scale: vp.device_scale,
            scale_x: vp.scale_x,
            scale_y: vp.scale_y,
            texture_top_at_v0: true,
        };
        let Some(placement) = overlay_placement(&input) else {
            return false;
        };
        if !append(placement) {
            return false;
        }
    }
    true
}

/// # Safety
/// `gpu` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_texture(gpu: *const LightningCursorGpu) -> u32 {
    unsafe { gpu.as_ref() }.map_or(0, |g| g.texture)
}

/// # Safety
/// `gpu` must be null or returned by `lightning_cursor_gpu_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_release(gpu: *mut LightningCursorGpu) -> bool {
    let Some(g) = (unsafe { gpu.as_mut() }) else {
        return true;
    };
    if g.context == EGL_NO_CONTEXT {
        unsafe { drop(Box::from_raw(gpu)) };
        return true;
    }
    if !g.current() {
        return false;
    }
    unsafe {
        if !g.fence.is_null() {
            gl::epoxy_glDeleteSync(g.fence);
        }
        gl::epoxy_glDeleteTextures(1, &g.texture);
        gl::epoxy_glDeleteVertexArrays(1, &g.vao);
        gl::epoxy_glDeleteProgram(g.program);
        drop(Box::from_raw(gpu));
    }
    true
}

/// # Safety
/// `gpu` must be null or returned by `lightning_cursor_gpu_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_gpu_abandon_after_context_destroy(
    gpu: *mut LightningCursorGpu,
) {
    if !gpu.is_null() {
        unsafe { drop(Box::from_raw(gpu)) };
    }
}
