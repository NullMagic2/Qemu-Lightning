//! Module: lightning.display.gl
//! Purpose: Minimal libepoxy GL/EGL FFI bindings and bounded RAII `StateGuard`.
//! Created: 2026-12-25
//! Architecture: Calls libepoxy's exported `epoxy_gl*` / `epoxy_egl*` dispatch pointers directly
//! without extra C wrappers; replaces `gpu_state.hpp` with a Rust `Drop` guard.

#![allow(non_upper_case_globals, dead_code)]

use core::ffi::{c_char, c_int, c_uint, c_void};

pub type GLenum = c_uint;
pub type GLboolean = u8;
pub type GLbitfield = c_uint;
pub type GLint = c_int;
pub type GLuint = c_uint;
pub type GLsizei = c_int;
pub type GLfloat = f32;
pub type GLintptr = isize;
pub type GLsizeiptr = isize;
pub type GLuint64 = u64;
pub type GLsync = *mut c_void;

pub type EGLBoolean = c_uint;
pub type EGLint = i32;
pub type EGLAttrib = isize;
pub type EGLDisplay = *mut c_void;
pub type EGLContext = *mut c_void;
pub type EGLSurface = *mut c_void;
pub type EGLImageKHR = *mut c_void;
pub type EGLSyncKHR = *mut c_void;
pub type EGLClientBuffer = *mut c_void;
pub type EGLDeviceEXT = *mut c_void;

pub const EGL_NO_DISPLAY: EGLDisplay = core::ptr::null_mut();
pub const EGL_NO_CONTEXT: EGLContext = core::ptr::null_mut();
pub const EGL_NO_SURFACE: EGLSurface = core::ptr::null_mut();
pub const EGL_NO_IMAGE_KHR: EGLImageKHR = core::ptr::null_mut();
pub const EGL_NO_SYNC_KHR: EGLSyncKHR = core::ptr::null_mut();
pub const EGL_TRUE: EGLBoolean = 1;
pub const EGL_NONE: EGLint = 0x3038;
pub const EGL_EXTENSIONS: EGLint = 0x3055;
pub const EGL_DRAW: EGLint = 0x3059;
pub const EGL_READ: EGLint = 0x305A;
pub const EGL_GL_TEXTURE_2D_KHR: GLenum = 0x30B1;
pub const EGL_GL_TEXTURE_LEVEL_KHR: EGLint = 0x30BC;
pub const EGL_IMAGE_PRESERVED_KHR: EGLint = 0x30D2;
pub const EGL_SYNC_FENCE_KHR: GLenum = 0x30F9;
pub const EGL_DEVICE_EXT: EGLint = 0x322C;
pub const EGL_DRM_RENDER_NODE_FILE_EXT: EGLint = 0x3377;

pub const GL_FALSE: GLboolean = 0;
pub const GL_TRUE: GLboolean = 1;
pub const GL_NO_ERROR: GLenum = 0;
pub const GL_ONE: GLenum = 1;
pub const GL_MAP_READ_BIT: GLbitfield = 0x0001;
pub const GL_MAP_WRITE_BIT: GLbitfield = 0x0002;
pub const GL_TRIANGLES: GLenum = 0x0004;
pub const GL_TRIANGLE_STRIP: GLenum = 0x0005;
pub const GL_MAP_UNSYNCHRONIZED_BIT: GLbitfield = 0x0020;
pub const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
pub const GL_FRONT: GLenum = 0x0404;
pub const GL_BACK: GLenum = 0x0405;
pub const GL_FRONT_AND_BACK: GLenum = 0x0408;
pub const GL_POLYGON_MODE: GLenum = 0x0B40;
pub const GL_CULL_FACE: GLenum = 0x0B44;
pub const GL_DEPTH_TEST: GLenum = 0x0B71;
pub const GL_STENCIL_TEST: GLenum = 0x0B90;
pub const GL_VIEWPORT: GLenum = 0x0BA2;
pub const GL_DITHER: GLenum = 0x0BD0;
pub const GL_BLEND: GLenum = 0x0BE2;
pub const GL_COLOR_LOGIC_OP: GLenum = 0x0BF2;
pub const GL_SCISSOR_BOX: GLenum = 0x0C10;
pub const GL_SCISSOR_TEST: GLenum = 0x0C11;
pub const GL_COLOR_WRITEMASK: GLenum = 0x0C23;
pub const GL_UNPACK_SWAP_BYTES: GLenum = 0x0CF0;
pub const GL_UNPACK_ROW_LENGTH: GLenum = 0x0CF2;
pub const GL_UNPACK_SKIP_ROWS: GLenum = 0x0CF3;
pub const GL_UNPACK_SKIP_PIXELS: GLenum = 0x0CF4;
pub const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
pub const GL_PACK_SWAP_BYTES: GLenum = 0x0D00;
pub const GL_PACK_ROW_LENGTH: GLenum = 0x0D02;
pub const GL_PACK_SKIP_ROWS: GLenum = 0x0D03;
pub const GL_PACK_SKIP_PIXELS: GLenum = 0x0D04;
pub const GL_PACK_ALIGNMENT: GLenum = 0x0D05;
pub const GL_MAX_TEXTURE_SIZE: GLenum = 0x0D33;
pub const GL_TEXTURE_2D: GLenum = 0x0DE1;
pub const GL_TEXTURE_WIDTH: GLenum = 0x1000;
pub const GL_TEXTURE_HEIGHT: GLenum = 0x1001;
pub const GL_UNSIGNED_BYTE: GLenum = 0x1401;
pub const GL_FLOAT: GLenum = 0x1406;
pub const GL_COLOR: GLenum = 0x1800;
pub const GL_RGBA: GLenum = 0x1908;
pub const GL_FILL: GLenum = 0x1B02;
pub const GL_VENDOR: GLenum = 0x1F00;
pub const GL_RENDERER: GLenum = 0x1F01;
pub const GL_NEAREST: GLint = 0x2600;
pub const GL_LINEAR: GLint = 0x2601;
pub const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
pub const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
pub const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
pub const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;
pub const GL_FUNC_ADD: GLenum = 0x8006;
pub const GL_BLEND_EQUATION_RGB: GLenum = 0x8009;
pub const GL_RGBA8: GLint = 0x8058;
pub const GL_TEXTURE_BINDING_2D: GLenum = 0x8069;
pub const GL_SAMPLE_ALPHA_TO_COVERAGE: GLenum = 0x809E;
pub const GL_SAMPLE_COVERAGE: GLenum = 0x80A0;
pub const GL_BLEND_DST_RGB: GLenum = 0x80C8;
pub const GL_BLEND_SRC_RGB: GLenum = 0x80C9;
pub const GL_BLEND_DST_ALPHA: GLenum = 0x80CA;
pub const GL_BLEND_SRC_ALPHA: GLenum = 0x80CB;
pub const GL_BGRA: GLenum = 0x80E1;
pub const GL_CLAMP_TO_EDGE: GLint = 0x812F;
pub const GL_R8UI: GLint = 0x8232;
pub const GL_TEXTURE0: GLenum = 0x84C0;
pub const GL_ACTIVE_TEXTURE: GLenum = 0x84E0;
pub const GL_VERTEX_ARRAY_BINDING: GLenum = 0x85B5;
pub const GL_RGBA16F: GLint = 0x881A;
pub const GL_BLEND_EQUATION_ALPHA: GLenum = 0x883D;
pub const GL_STREAM_DRAW: GLenum = 0x88E0;
pub const GL_STREAM_READ: GLenum = 0x88E1;
pub const GL_PIXEL_PACK_BUFFER: GLenum = 0x88EB;
pub const GL_PIXEL_UNPACK_BUFFER: GLenum = 0x88EC;
pub const GL_PIXEL_PACK_BUFFER_BINDING: GLenum = 0x88ED;
pub const GL_PIXEL_UNPACK_BUFFER_BINDING: GLenum = 0x88EF;
pub const GL_SAMPLER_BINDING: GLenum = 0x8919;
pub const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
pub const GL_VERTEX_SHADER: GLenum = 0x8B31;
pub const GL_COMPILE_STATUS: GLenum = 0x8B81;
pub const GL_LINK_STATUS: GLenum = 0x8B82;
pub const GL_CURRENT_PROGRAM: GLenum = 0x8B8D;
pub const GL_RASTERIZER_DISCARD: GLenum = 0x8C89;
pub const GL_DRAW_FRAMEBUFFER_BINDING: GLenum = 0x8CA6;
pub const GL_READ_FRAMEBUFFER: GLenum = 0x8CA8;
pub const GL_DRAW_FRAMEBUFFER: GLenum = 0x8CA9;
pub const GL_READ_FRAMEBUFFER_BINDING: GLenum = 0x8CAA;
pub const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
pub const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
pub const GL_FRAMEBUFFER: GLenum = 0x8D40;
pub const GL_RED_INTEGER: GLenum = 0x8D94;
pub const GL_FRAMEBUFFER_SRGB: GLenum = 0x8DB9;
pub const GL_SYNC_GPU_COMMANDS_COMPLETE: GLenum = 0x9117;
pub const GL_ALREADY_SIGNALED: GLenum = 0x911A;
pub const GL_TIMEOUT_EXPIRED: GLenum = 0x911B;
pub const GL_CONDITION_SATISFIED: GLenum = 0x911C;
pub const GL_WAIT_FAILED: GLenum = 0x911D;

unsafe extern "C" {
    pub fn epoxy_gl_version() -> c_int;
    pub fn epoxy_is_desktop_gl() -> bool;
    pub fn epoxy_has_gl_extension(extension: *const c_char) -> bool;
    pub fn epoxy_has_egl_extension(dpy: EGLDisplay, extension: *const c_char) -> bool;

    pub static epoxy_glActiveTexture: unsafe extern "C" fn(GLenum);
    pub static epoxy_glAttachShader: unsafe extern "C" fn(GLuint, GLuint);
    pub static epoxy_glBindBuffer: unsafe extern "C" fn(GLenum, GLuint);
    pub static epoxy_glBindFramebuffer: unsafe extern "C" fn(GLenum, GLuint);
    pub static epoxy_glBindSampler: unsafe extern "C" fn(GLuint, GLuint);
    pub static epoxy_glBindTexture: unsafe extern "C" fn(GLenum, GLuint);
    pub static epoxy_glBindVertexArray: unsafe extern "C" fn(GLuint);
    pub static epoxy_glBlendEquation: unsafe extern "C" fn(GLenum);
    pub static epoxy_glBlendEquationSeparate: unsafe extern "C" fn(GLenum, GLenum);
    pub static epoxy_glBlendFuncSeparate: unsafe extern "C" fn(GLenum, GLenum, GLenum, GLenum);
    pub static epoxy_glBlitFramebuffer: unsafe extern "C" fn(
        GLint,
        GLint,
        GLint,
        GLint,
        GLint,
        GLint,
        GLint,
        GLint,
        GLbitfield,
        GLenum,
    );
    pub static epoxy_glBufferData:
        unsafe extern "C" fn(GLenum, GLsizeiptr, *const c_void, GLenum);
    pub static epoxy_glCheckFramebufferStatus: unsafe extern "C" fn(GLenum) -> GLenum;
    pub static epoxy_glClearBufferfv: unsafe extern "C" fn(GLenum, GLint, *const GLfloat);
    pub static epoxy_glClientWaitSync: unsafe extern "C" fn(GLsync, GLbitfield, GLuint64) -> GLenum;
    pub static epoxy_glColorMask:
        unsafe extern "C" fn(GLboolean, GLboolean, GLboolean, GLboolean);
    pub static epoxy_glCompileShader: unsafe extern "C" fn(GLuint);
    pub static epoxy_glCreateProgram: unsafe extern "C" fn() -> GLuint;
    pub static epoxy_glCreateShader: unsafe extern "C" fn(GLenum) -> GLuint;
    pub static epoxy_glDeleteBuffers: unsafe extern "C" fn(GLsizei, *const GLuint);
    pub static epoxy_glDeleteFramebuffers: unsafe extern "C" fn(GLsizei, *const GLuint);
    pub static epoxy_glDeleteProgram: unsafe extern "C" fn(GLuint);
    pub static epoxy_glDeleteShader: unsafe extern "C" fn(GLuint);
    pub static epoxy_glDeleteSync: unsafe extern "C" fn(GLsync);
    pub static epoxy_glDeleteTextures: unsafe extern "C" fn(GLsizei, *const GLuint);
    pub static epoxy_glDeleteVertexArrays: unsafe extern "C" fn(GLsizei, *const GLuint);
    pub static epoxy_glDisable: unsafe extern "C" fn(GLenum);
    pub static epoxy_glDrawArrays: unsafe extern "C" fn(GLenum, GLint, GLsizei);
    pub static epoxy_glDrawBuffer: unsafe extern "C" fn(GLenum);
    pub static epoxy_glEGLImageTargetTexture2DOES: unsafe extern "C" fn(GLenum, EGLImageKHR);
    pub static epoxy_glEnable: unsafe extern "C" fn(GLenum);
    pub static epoxy_glFenceSync: unsafe extern "C" fn(GLenum, GLbitfield) -> GLsync;
    pub static epoxy_glFlush: unsafe extern "C" fn();
    pub static epoxy_glFramebufferTexture2D:
        unsafe extern "C" fn(GLenum, GLenum, GLenum, GLuint, GLint);
    pub static epoxy_glGenBuffers: unsafe extern "C" fn(GLsizei, *mut GLuint);
    pub static epoxy_glGenFramebuffers: unsafe extern "C" fn(GLsizei, *mut GLuint);
    pub static epoxy_glGenTextures: unsafe extern "C" fn(GLsizei, *mut GLuint);
    pub static epoxy_glGenVertexArrays: unsafe extern "C" fn(GLsizei, *mut GLuint);
    pub static epoxy_glGetBooleanv: unsafe extern "C" fn(GLenum, *mut GLboolean);
    pub static epoxy_glGetError: unsafe extern "C" fn() -> GLenum;
    pub static epoxy_glGetIntegeri_v: unsafe extern "C" fn(GLenum, GLuint, *mut GLint);
    pub static epoxy_glGetIntegerv: unsafe extern "C" fn(GLenum, *mut GLint);
    pub static epoxy_glGetProgramInfoLog:
        unsafe extern "C" fn(GLuint, GLsizei, *mut GLsizei, *mut c_char);
    pub static epoxy_glGetProgramiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint);
    pub static epoxy_glGetShaderInfoLog:
        unsafe extern "C" fn(GLuint, GLsizei, *mut GLsizei, *mut c_char);
    pub static epoxy_glGetShaderiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint);
    pub static epoxy_glGetString: unsafe extern "C" fn(GLenum) -> *const u8;
    pub static epoxy_glGetTexLevelParameteriv:
        unsafe extern "C" fn(GLenum, GLint, GLenum, *mut GLint);
    pub static epoxy_glGetUniformLocation: unsafe extern "C" fn(GLuint, *const c_char) -> GLint;
    pub static epoxy_glIsEnabled: unsafe extern "C" fn(GLenum) -> GLboolean;
    pub static epoxy_glIsSync: unsafe extern "C" fn(GLsync) -> GLboolean;
    pub static epoxy_glIsTexture: unsafe extern "C" fn(GLuint) -> GLboolean;
    pub static epoxy_glLinkProgram: unsafe extern "C" fn(GLuint);
    pub static epoxy_glMapBufferRange:
        unsafe extern "C" fn(GLenum, GLintptr, GLsizeiptr, GLbitfield) -> *mut c_void;
    pub static epoxy_glPixelStorei: unsafe extern "C" fn(GLenum, GLint);
    pub static epoxy_glPolygonMode: unsafe extern "C" fn(GLenum, GLenum);
    pub static epoxy_glReadBuffer: unsafe extern "C" fn(GLenum);
    pub static epoxy_glReadPixels:
        unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei, GLenum, GLenum, *mut c_void);
    pub static epoxy_glScissor: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei);
    pub static epoxy_glShaderSource:
        unsafe extern "C" fn(GLuint, GLsizei, *const *const c_char, *const GLint);
    pub static epoxy_glTexImage2D: unsafe extern "C" fn(
        GLenum,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLint,
        GLenum,
        GLenum,
        *const c_void,
    );
    pub static epoxy_glTexParameteri: unsafe extern "C" fn(GLenum, GLenum, GLint);
    pub static epoxy_glTexSubImage2D: unsafe extern "C" fn(
        GLenum,
        GLint,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLenum,
        GLenum,
        *const c_void,
    );
    pub static epoxy_glUniform1i: unsafe extern "C" fn(GLint, GLint);
    pub static epoxy_glUniform1ui: unsafe extern "C" fn(GLint, GLuint);
    pub static epoxy_glUniform2i: unsafe extern "C" fn(GLint, GLint, GLint);
    pub static epoxy_glUniform2iv: unsafe extern "C" fn(GLint, GLsizei, *const GLint);
    pub static epoxy_glUniform3iv: unsafe extern "C" fn(GLint, GLsizei, *const GLint);
    pub static epoxy_glUniform3ui: unsafe extern "C" fn(GLint, GLuint, GLuint, GLuint);
    pub static epoxy_glUniform4f: unsafe extern "C" fn(GLint, GLfloat, GLfloat, GLfloat, GLfloat);
    pub static epoxy_glUniform4i: unsafe extern "C" fn(GLint, GLint, GLint, GLint, GLint);
    pub static epoxy_glUniform4ui: unsafe extern "C" fn(GLint, GLuint, GLuint, GLuint, GLuint);
    pub static epoxy_glUnmapBuffer: unsafe extern "C" fn(GLenum) -> GLboolean;
    pub static epoxy_glUseProgram: unsafe extern "C" fn(GLuint);
    pub static epoxy_glViewport: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei);

    pub static epoxy_eglCreateImageKHR: unsafe extern "C" fn(
        EGLDisplay,
        EGLContext,
        GLenum,
        EGLClientBuffer,
        *const EGLint,
    ) -> EGLImageKHR;
    pub static epoxy_eglCreateSyncKHR:
        unsafe extern "C" fn(EGLDisplay, GLenum, *const EGLint) -> EGLSyncKHR;
    pub static epoxy_eglDestroyImageKHR:
        unsafe extern "C" fn(EGLDisplay, EGLImageKHR) -> EGLBoolean;
    pub static epoxy_eglDestroySyncKHR: unsafe extern "C" fn(EGLDisplay, EGLSyncKHR) -> EGLBoolean;
    pub static epoxy_eglGetCurrentContext: unsafe extern "C" fn() -> EGLContext;
    pub static epoxy_eglGetCurrentDisplay: unsafe extern "C" fn() -> EGLDisplay;
    pub static epoxy_eglGetCurrentSurface: unsafe extern "C" fn(EGLint) -> EGLSurface;
    pub static epoxy_eglGetError: unsafe extern "C" fn() -> EGLint;
    pub static epoxy_eglMakeCurrent:
        unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean;
    pub static epoxy_eglQueryDeviceStringEXT:
        unsafe extern "C" fn(EGLDeviceEXT, EGLint) -> *const c_char;
    pub static epoxy_eglQueryDisplayAttribEXT:
        unsafe extern "C" fn(EGLDisplay, EGLint, *mut EGLAttrib) -> EGLBoolean;
    pub static epoxy_eglWaitSyncKHR: unsafe extern "C" fn(EGLDisplay, EGLSyncKHR, EGLint) -> EGLint;
}

const RENDER_SWITCHES: [GLenum; 11] = [
    GL_BLEND,
    GL_DEPTH_TEST,
    GL_STENCIL_TEST,
    GL_CULL_FACE,
    GL_SCISSOR_TEST,
    GL_DITHER,
    GL_FRAMEBUFFER_SRGB,
    GL_COLOR_LOGIC_OP,
    GL_RASTERIZER_DISCARD,
    GL_SAMPLE_ALPHA_TO_COVERAGE,
    GL_SAMPLE_COVERAGE,
];

const PIXEL_STORES: [GLenum; 10] = [
    GL_PACK_ALIGNMENT,
    GL_PACK_ROW_LENGTH,
    GL_PACK_SKIP_ROWS,
    GL_PACK_SKIP_PIXELS,
    GL_UNPACK_ALIGNMENT,
    GL_UNPACK_ROW_LENGTH,
    GL_UNPACK_SKIP_ROWS,
    GL_UNPACK_SKIP_PIXELS,
    GL_PACK_SWAP_BYTES,
    GL_UNPACK_SWAP_BYTES,
];

pub unsafe fn drain_preexisting_errors() -> GLenum {
    let mut first = GL_NO_ERROR;
    for _ in 0..16 {
        let error = unsafe { epoxy_glGetError() };
        if error == GL_NO_ERROR {
            break;
        }
        if first == GL_NO_ERROR {
            first = error;
        }
    }
    first
}

/// Saves and restores GL 3.3 core state across console boundary draws/uploads.
pub struct StateGuard {
    draw: GLint,
    read: GLint,
    program: GLint,
    vao: GLint,
    active: GLint,
    pack: GLint,
    unpack: GLint,
    viewport: [GLint; 4],
    scissor: [GLint; 4],
    blend: [GLint; 6],
    polygon: [GLint; 2],
    textures: [GLint; 4],
    samplers: [GLint; 4],
    mask: [GLboolean; 4],
    switches: [GLboolean; RENDER_SWITCHES.len()],
    stores: [GLint; PIXEL_STORES.len()],
}

impl StateGuard {
    pub unsafe fn new() -> Self {
        let mut s = Self {
            draw: 0,
            read: 0,
            program: 0,
            vao: 0,
            active: 0,
            pack: 0,
            unpack: 0,
            viewport: [0; 4],
            scissor: [0; 4],
            blend: [0; 6],
            polygon: [0; 2],
            textures: [0; 4],
            samplers: [0; 4],
            mask: [0; 4],
            switches: [0; RENDER_SWITCHES.len()],
            stores: [0; PIXEL_STORES.len()],
        };
        unsafe {
            epoxy_glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut s.draw);
            epoxy_glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut s.read);
            epoxy_glGetIntegerv(GL_CURRENT_PROGRAM, &mut s.program);
            epoxy_glGetIntegerv(GL_VERTEX_ARRAY_BINDING, &mut s.vao);
            epoxy_glGetIntegerv(GL_VIEWPORT, s.viewport.as_mut_ptr());
            epoxy_glGetIntegerv(GL_SCISSOR_BOX, s.scissor.as_mut_ptr());
            epoxy_glGetIntegerv(GL_POLYGON_MODE, s.polygon.as_mut_ptr());
            epoxy_glGetBooleanv(GL_COLOR_WRITEMASK, s.mask.as_mut_ptr());
            epoxy_glGetIntegerv(GL_ACTIVE_TEXTURE, &mut s.active);
            epoxy_glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &mut s.pack);
            epoxy_glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &mut s.unpack);
            epoxy_glGetIntegerv(GL_BLEND_SRC_RGB, &mut s.blend[0]);
            epoxy_glGetIntegerv(GL_BLEND_DST_RGB, &mut s.blend[1]);
            epoxy_glGetIntegerv(GL_BLEND_SRC_ALPHA, &mut s.blend[2]);
            epoxy_glGetIntegerv(GL_BLEND_DST_ALPHA, &mut s.blend[3]);
            epoxy_glGetIntegerv(GL_BLEND_EQUATION_RGB, &mut s.blend[4]);
            epoxy_glGetIntegerv(GL_BLEND_EQUATION_ALPHA, &mut s.blend[5]);

            for i in 0..s.textures.len() {
                epoxy_glActiveTexture(GL_TEXTURE0 + i as GLenum);
                epoxy_glGetIntegerv(GL_TEXTURE_BINDING_2D, &mut s.textures[i]);
                epoxy_glGetIntegeri_v(GL_SAMPLER_BINDING, i as GLuint, &mut s.samplers[i]);
                epoxy_glBindSampler(i as GLuint, 0);
            }
            for (i, &cap) in RENDER_SWITCHES.iter().enumerate() {
                s.switches[i] = epoxy_glIsEnabled(cap);
                epoxy_glDisable(cap);
            }
            for (i, &store) in PIXEL_STORES.iter().enumerate() {
                epoxy_glGetIntegerv(store, &mut s.stores[i]);
                epoxy_glPixelStorei(store, if i == 0 || i == 4 { 1 } else { 0 });
            }
            epoxy_glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
            epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
            epoxy_glColorMask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
            epoxy_glPolygonMode(GL_FRONT_AND_BACK, GL_FILL);
            epoxy_glActiveTexture(GL_TEXTURE0);
        }
        s
    }
}

impl Drop for StateGuard {
    fn drop(&mut self) {
        unsafe {
            epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, self.draw as GLuint);
            epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, self.read as GLuint);
            epoxy_glUseProgram(self.program as GLuint);
            epoxy_glBindVertexArray(self.vao as GLuint);
            epoxy_glViewport(
                self.viewport[0],
                self.viewport[1],
                self.viewport[2],
                self.viewport[3],
            );
            epoxy_glScissor(
                self.scissor[0],
                self.scissor[1],
                self.scissor[2],
                self.scissor[3],
            );
            epoxy_glColorMask(self.mask[0], self.mask[1], self.mask[2], self.mask[3]);
            epoxy_glBlendFuncSeparate(
                self.blend[0] as GLenum,
                self.blend[1] as GLenum,
                self.blend[2] as GLenum,
                self.blend[3] as GLenum,
            );
            epoxy_glBlendEquationSeparate(self.blend[4] as GLenum, self.blend[5] as GLenum);
            if self.polygon[0] == self.polygon[1] {
                epoxy_glPolygonMode(GL_FRONT_AND_BACK, self.polygon[0] as GLenum);
            } else {
                epoxy_glPolygonMode(GL_FRONT, self.polygon[0] as GLenum);
                epoxy_glPolygonMode(GL_BACK, self.polygon[1] as GLenum);
            }
            for (i, &cap) in RENDER_SWITCHES.iter().enumerate() {
                if self.switches[i] != 0 {
                    epoxy_glEnable(cap);
                } else {
                    epoxy_glDisable(cap);
                }
            }
            for i in 0..self.textures.len() {
                epoxy_glActiveTexture(GL_TEXTURE0 + i as GLenum);
                epoxy_glBindTexture(GL_TEXTURE_2D, self.textures[i] as GLuint);
                epoxy_glBindSampler(i as GLuint, self.samplers[i] as GLuint);
            }
            epoxy_glActiveTexture(self.active as GLenum);
            epoxy_glBindBuffer(GL_PIXEL_PACK_BUFFER, self.pack as GLuint);
            epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, self.unpack as GLuint);
            for (i, &store) in PIXEL_STORES.iter().enumerate() {
                epoxy_glPixelStorei(store, self.stores[i]);
            }
        }
    }
}
