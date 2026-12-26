//! Module: lightning.display.gl_area_bridge
//! Purpose: Cross-context-group EGLImage sibling bridge and producer-group GLsync retirement.
//! Created: 2026-12-25

use crate::gl::{
    self, EGL_DRAW, EGL_GL_TEXTURE_2D_KHR, EGL_GL_TEXTURE_LEVEL_KHR, EGL_IMAGE_PRESERVED_KHR,
    EGL_NO_CONTEXT, EGL_NO_DISPLAY, EGL_NO_IMAGE_KHR, EGL_NO_SURFACE, EGL_NO_SYNC_KHR, EGL_NONE,
    EGL_READ, EGL_SYNC_FENCE_KHR, EGL_TRUE, EGLClientBuffer, EGLContext, EGLDisplay, EGLImageKHR,
    EGLSurface, EGLint, GL_CLAMP_TO_EDGE, GL_NEAREST, GL_NO_ERROR, GL_SYNC_GPU_COMMANDS_COMPLETE,
    GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_WRAP_S,
    GL_TEXTURE_WRAP_T, GLsync, GLuint, StateGuard,
};
use crate::types::LIGHTNING_GDI_MAX_DIMENSION;
use core::ffi::c_void;

pub struct LightningGlAreaBridge {
    display: EGLDisplay,
    producer: EGLContext,
    draw: EGLSurface,
    read: EGLSurface,
    consumer: EGLContext,
    image: EGLImageKHR,
    imported: GLuint,
    lost: bool,
    consumer_retired: bool,
}

impl Default for LightningGlAreaBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningGlAreaBridge {
    pub fn new() -> Self {
        Self {
            display: EGL_NO_DISPLAY,
            producer: EGL_NO_CONTEXT,
            draw: EGL_NO_SURFACE,
            read: EGL_NO_SURFACE,
            consumer: EGL_NO_CONTEXT,
            image: EGL_NO_IMAGE_KHR,
            imported: 0,
            lost: false,
            consumer_retired: true,
        }
    }
}

fn extensions(display: EGLDisplay) -> bool {
    unsafe {
        display != EGL_NO_DISPLAY
            && gl::epoxy_has_egl_extension(display, c"EGL_KHR_image_base".as_ptr())
            && gl::epoxy_has_egl_extension(display, c"EGL_KHR_gl_texture_2D_image".as_ptr())
            && gl::epoxy_has_egl_extension(display, c"EGL_KHR_fence_sync".as_ptr())
            && gl::epoxy_has_egl_extension(display, c"EGL_KHR_wait_sync".as_ptr())
            && gl::epoxy_has_egl_extension(display, c"EGL_KHR_surfaceless_context".as_ptr())
            && gl::epoxy_has_gl_extension(c"GL_OES_EGL_image".as_ptr())
    }
}

struct ProducerScope<'a> {
    bridge: &'a mut LightningGlAreaBridge,
    display: EGLDisplay,
    context: EGLContext,
    draw: EGLSurface,
    read: EGLSurface,
    active: bool,
}

impl<'a> ProducerScope<'a> {
    unsafe fn new(bridge: &'a mut LightningGlAreaBridge) -> Self {
        let display = unsafe { gl::epoxy_eglGetCurrentDisplay() };
        let context = unsafe { gl::epoxy_eglGetCurrentContext() };
        let draw = unsafe { gl::epoxy_eglGetCurrentSurface(EGL_DRAW) };
        let read = unsafe { gl::epoxy_eglGetCurrentSurface(EGL_READ) };
        let active = if display == bridge.display && context != EGL_NO_CONTEXT {
            unsafe {
                gl::epoxy_eglMakeCurrent(bridge.display, bridge.draw, bridge.read, bridge.producer)
                    == EGL_TRUE
            }
        } else {
            false
        };
        Self {
            bridge,
            display,
            context,
            draw,
            read,
            active,
        }
    }

    fn restore(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        if unsafe { gl::epoxy_eglMakeCurrent(self.display, self.draw, self.read, self.context) }
            != EGL_TRUE
        {
            self.bridge.lost = true;
            return false;
        }
        true
    }
}

impl Drop for ProducerScope<'_> {
    fn drop(&mut self) {
        if self.active {
            self.restore();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_gl_area_bridge_new() -> *mut LightningGlAreaBridge {
    Box::into_raw(Box::new(LightningGlAreaBridge::new()))
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_capture(
    bridge: *mut LightningGlAreaBridge,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return false;
    };
    let display = unsafe { gl::epoxy_eglGetCurrentDisplay() };
    let context = unsafe { gl::epoxy_eglGetCurrentContext() };
    if b.lost || b.producer != EGL_NO_CONTEXT || context == EGL_NO_CONTEXT || !extensions(display) {
        return false;
    }
    b.display = display;
    b.producer = context;
    b.draw = EGL_NO_SURFACE;
    b.read = EGL_NO_SURFACE;
    true
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_supported(
    bridge: *mut LightningGlAreaBridge,
    producer_fence: *mut c_void,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return false;
    };
    if b.lost
        || b.producer == EGL_NO_CONTEXT
        || unsafe { gl::epoxy_eglGetCurrentDisplay() } != b.display
        || !extensions(b.display)
    {
        return false;
    }
    let mut producer = unsafe { ProducerScope::new(b) };
    if !producer.active {
        return false;
    }
    let valid = producer_fence.is_null() || unsafe { gl::epoxy_glIsSync(producer_fence) } != 0;
    producer.restore() && valid
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_stage(
    bridge: *mut LightningGlAreaBridge,
    texture: u32,
    width: u32,
    height: u32,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return false;
    };
    if b.lost
        || texture == 0
        || width == 0
        || height == 0
        || width > LIGHTNING_GDI_MAX_DIMENSION
        || height > LIGHTNING_GDI_MAX_DIMENSION
        || unsafe { gl::epoxy_eglGetCurrentDisplay() } != b.display
        || unsafe { gl::epoxy_eglGetCurrentContext() } != b.producer
        || unsafe { gl::epoxy_glIsTexture(texture) } == 0
    {
        return false;
    }
    let attributes: [EGLint; 5] = [
        EGL_GL_TEXTURE_LEVEL_KHR,
        0,
        EGL_IMAGE_PRESERVED_KHR,
        EGL_TRUE as EGLint,
        EGL_NONE,
    ];
    let image = unsafe {
        gl::epoxy_eglCreateImageKHR(
            b.display,
            b.producer,
            EGL_GL_TEXTURE_2D_KHR,
            texture as usize as EGLClientBuffer,
            attributes.as_ptr(),
        )
    };
    if image == EGL_NO_IMAGE_KHR {
        return false;
    }
    if b.image != EGL_NO_IMAGE_KHR {
        unsafe { gl::epoxy_eglDestroyImageKHR(b.display, b.image) };
    }
    b.image = image;
    true
}

/// # Safety
/// `bridge` and `texture` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_import(
    bridge: *mut LightningGlAreaBridge,
    texture: *mut u32,
) -> bool {
    let (Some(b), Some(out)) = (unsafe { bridge.as_mut() }, unsafe { texture.as_mut() }) else {
        return false;
    };
    let current = unsafe { gl::epoxy_eglGetCurrentContext() };
    if b.lost
        || b.image == EGL_NO_IMAGE_KHR
        || unsafe { gl::epoxy_eglGetCurrentDisplay() } != b.display
        || current == EGL_NO_CONTEXT
        || (b.consumer != EGL_NO_CONTEXT && b.consumer != current)
    {
        return false;
    }
    let mut imported: GLuint = 0;
    {
        let _bindings = unsafe { StateGuard::new() };
        unsafe {
            gl::epoxy_glGenTextures(1, &mut imported);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, imported);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            gl::epoxy_glEGLImageTargetTexture2DOES(GL_TEXTURE_2D, b.image);
            if gl::epoxy_glGetError() != GL_NO_ERROR || imported == 0 {
                if imported != 0 {
                    gl::epoxy_glDeleteTextures(1, &imported);
                }
                return false;
            }
        }
    }
    if b.imported != 0 {
        unsafe { gl::epoxy_glDeleteTextures(1, &b.imported) };
    }
    b.imported = imported;
    b.consumer = current;
    b.consumer_retired = false;
    *out = imported;
    true
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_has_image(
    bridge: *const LightningGlAreaBridge,
) -> bool {
    unsafe { bridge.as_ref() }.is_some_and(|b| !b.lost && b.image != EGL_NO_IMAGE_KHR)
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_has_consumer(
    bridge: *const LightningGlAreaBridge,
) -> bool {
    unsafe { bridge.as_ref() }.is_some_and(|b| b.consumer != EGL_NO_CONTEXT)
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_consumer_used(
    bridge: *mut LightningGlAreaBridge,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return false;
    };
    if b.lost
        || b.consumer == EGL_NO_CONTEXT
        || unsafe { gl::epoxy_eglGetCurrentDisplay() } != b.display
        || unsafe { gl::epoxy_eglGetCurrentContext() } != b.consumer
    {
        return false;
    }
    b.consumer_retired = false;
    true
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_retire(
    bridge: *mut LightningGlAreaBridge,
    producer_fence: *mut c_void,
) -> *mut c_void {
    if bridge.is_null()
        || producer_fence.is_null()
        || !unsafe { lightning_gl_area_bridge_supported(bridge, producer_fence) }
    {
        return core::ptr::null_mut();
    }
    let b = unsafe { &mut *bridge };
    if b.lost {
        return core::ptr::null_mut();
    }
    let current = unsafe { gl::epoxy_eglGetCurrentContext() };
    if b.consumer != EGL_NO_CONTEXT {
        if current != b.consumer {
            return core::ptr::null_mut();
        }
    } else if !b.consumer_retired || current != b.producer {
        return core::ptr::null_mut();
    }
    let consumer =
        unsafe { gl::epoxy_eglCreateSyncKHR(b.display, EGL_SYNC_FENCE_KHR, core::ptr::null()) };
    if consumer == EGL_NO_SYNC_KHR {
        return core::ptr::null_mut();
    }
    unsafe { gl::epoxy_glFlush() };
    let display = b.display;
    let mut proxy: GLsync = core::ptr::null_mut();
    let restored = {
        let mut producer = unsafe { ProducerScope::new(b) };
        if producer.active && unsafe { gl::epoxy_eglWaitSyncKHR(display, consumer, 0) } != 0 {
            unsafe {
                proxy = gl::epoxy_glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
                gl::epoxy_glFlush();
                if gl::epoxy_glGetError() != GL_NO_ERROR && !proxy.is_null() {
                    gl::epoxy_glDeleteSync(proxy);
                    proxy = core::ptr::null_mut();
                }
            }
        }
        producer.restore()
    };
    unsafe { gl::epoxy_eglDestroySyncKHR(display, consumer) };
    if !restored {
        b.lost = true;
        return core::ptr::null_mut();
    }
    if !proxy.is_null() {
        b.consumer_retired = true;
    }
    proxy
}

/// # Safety
/// `bridge` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_release_consumer(
    bridge: *mut LightningGlAreaBridge,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return true;
    };
    if b.consumer != EGL_NO_CONTEXT
        && (!b.consumer_retired
            || unsafe { gl::epoxy_eglGetCurrentDisplay() } != b.display
            || unsafe { gl::epoxy_eglGetCurrentContext() } != b.consumer)
    {
        b.lost = true;
        return false;
    }
    if b.imported != 0 {
        unsafe { gl::epoxy_glDeleteTextures(1, &b.imported) };
    }
    b.imported = 0;
    b.consumer = EGL_NO_CONTEXT;
    true
}

/// # Safety
/// `bridge` must be null or returned by `lightning_gl_area_bridge_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gl_area_bridge_release(
    bridge: *mut LightningGlAreaBridge,
) -> bool {
    let Some(b) = (unsafe { bridge.as_mut() }) else {
        return true;
    };
    if b.consumer != EGL_NO_CONTEXT || b.imported != 0 {
        return false;
    }
    if b.image != EGL_NO_IMAGE_KHR {
        unsafe { gl::epoxy_eglDestroyImageKHR(b.display, b.image) };
    }
    unsafe { drop(Box::from_raw(bridge)) };
    true
}
