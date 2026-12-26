//! Module: lightning.manager.display.dmabuf
//! Purpose: Copy GPU frames to memory when the window cannot draw them directly.
//! Created: 2026-12-25
//! Architecture: A windowless EGL context imports each buffer once as a texture. Only the changed
//! rows are copied to memory. EGL and GLES are opened at run time, so a host without them still
//! has shared-memory and VNC displays.
use super::picture::{Area, Order, Source, PIXEL_BYTES};
use anyhow::{ensure, Result};
use lightning_protocol::viewer_wire::ScanoutDmabufPayload;
use std::{
    ffi::{c_char, c_int, c_uint, c_void, CStr},
    os::fd::{AsRawFd, OwnedFd},
    ptr,
    rc::Rc,
    sync::Arc,
};

type Handle = *mut c_void;

const EGL_LIBRARY: &CStr = c"libEGL.so.1";
const GLES_LIBRARY: &CStr = c"libGLESv2.so.2";
const EGL_PLATFORM_DEVICE: c_uint = 0x313F;
const EGL_EXTENSIONS: c_int = 0x3055;
const EGL_OPENGL_ES_API: c_uint = 0x30A0;
const EGL_CONTEXT_MAJOR_VERSION: c_int = 0x3098;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_ES2_BIT: c_int = 0x0004;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_NONE: c_int = 0x3038;
const EGL_WIDTH: c_int = 0x3057;
const EGL_HEIGHT: c_int = 0x3056;
const EGL_LINUX_DMA_BUF: c_uint = 0x3270;
const EGL_LINUX_DRM_FOURCC: c_int = 0x3271;
/// File descriptor, offset and pitch attributes of the first three planes.
const EGL_PLANES: [[c_int; 3]; 3] = [
    [0x3272, 0x3273, 0x3274],
    [0x3275, 0x3276, 0x3277],
    [0x3278, 0x3279, 0x327A],
];
const EGL_MODIFIERS: [[c_int; 2]; 3] = [[0x3443, 0x3444], [0x3445, 0x3446], [0x3447, 0x3448]];
const IMPORT_EXTENSION: &str = "EGL_EXT_image_dma_buf_import";
const MODIFIER_EXTENSION: &str = "EGL_EXT_image_dma_buf_import_modifiers";
const INVALID_MODIFIER: u64 = 0x00FF_FFFF_FFFF_FFFF;
const MAX_DEVICES: usize = 16;

const GL_TEXTURE_2D: c_uint = 0x0DE1;
const GL_FRAMEBUFFER: c_uint = 0x8D40;
const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8CD5;
const GL_RGBA: c_uint = 0x1908;
const GL_UNSIGNED_BYTE: c_uint = 0x1401;
const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
const GL_NEAREST: c_int = 0x2600;

/// Define a table of C functions found by name when the program runs.
macro_rules! functions {
    ($table:ident { $($field:ident = $symbol:literal: fn($($argument:ty),*) $(-> $result:ty)?;)* }) => {
        struct $table { $($field: unsafe extern "C" fn($($argument),*) $(-> $result)?,)* }

        impl $table {
            /// SAFETY: the finder must return functions with the signatures listed here.
            unsafe fn load(find: impl Fn(&CStr) -> Handle) -> Result<Self> {
                Ok(Self {
                    $($field: {
                        let address = find($symbol);
                        ensure!(!address.is_null(), "The graphics driver lacks {:?}", $symbol);
                        std::mem::transmute::<Handle, _>(address)
                    },)*
                })
            }
        }
    };
}

functions!(Egl {
    query_devices = c"eglQueryDevicesEXT": fn(c_int, *mut Handle, *mut c_int) -> c_uint;
    platform_display = c"eglGetPlatformDisplayEXT": fn(c_uint, Handle, *const c_int) -> Handle;
    initialize = c"eglInitialize": fn(Handle, *mut c_int, *mut c_int) -> c_uint;
    terminate = c"eglTerminate": fn(Handle) -> c_uint;
    query_string = c"eglQueryString": fn(Handle, c_int) -> *const c_char;
    bind_api = c"eglBindAPI": fn(c_uint) -> c_uint;
    choose_config = c"eglChooseConfig": fn(Handle, *const c_int, *mut Handle, c_int, *mut c_int) -> c_uint;
    create_context = c"eglCreateContext": fn(Handle, Handle, Handle, *const c_int) -> Handle;
    destroy_context = c"eglDestroyContext": fn(Handle, Handle) -> c_uint;
    make_current = c"eglMakeCurrent": fn(Handle, Handle, Handle, Handle) -> c_uint;
    create_image = c"eglCreateImageKHR": fn(Handle, Handle, c_uint, Handle, *const c_int) -> Handle;
    destroy_image = c"eglDestroyImageKHR": fn(Handle, Handle) -> c_uint;
});

functions!(Gles {
    gen_textures = c"glGenTextures": fn(c_int, *mut c_uint);
    delete_textures = c"glDeleteTextures": fn(c_int, *const c_uint);
    bind_texture = c"glBindTexture": fn(c_uint, c_uint);
    parameter = c"glTexParameteri": fn(c_uint, c_uint, c_int);
    image_target = c"glEGLImageTargetTexture2DOES": fn(c_uint, Handle);
    gen_framebuffers = c"glGenFramebuffers": fn(c_int, *mut c_uint);
    delete_framebuffers = c"glDeleteFramebuffers": fn(c_int, *const c_uint);
    bind_framebuffer = c"glBindFramebuffer": fn(c_uint, c_uint);
    attach = c"glFramebufferTexture2D": fn(c_uint, c_uint, c_uint, c_uint, c_int);
    status = c"glCheckFramebufferStatus": fn(c_uint) -> c_uint;
    read_pixels = c"glReadPixels": fn(c_int, c_int, c_int, c_int, c_uint, c_uint, *mut c_void);
});

fn open(name: &CStr) -> Result<Handle> {
    // SAFETY: a terminated name; the library stays loaded for the life of the program.
    let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    ensure!(!library.is_null(), "{name:?} is not installed");
    Ok(library)
}

/// A current context on one GPU.
struct Gpu {
    egl: Egl,
    gles: Gles,
    display: Handle,
    context: Handle,
    modifiers: bool,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        let none = ptr::null_mut();
        // SAFETY: every image and texture holds this context, so nothing else uses it now.
        unsafe {
            (self.egl.make_current)(self.display, none, none, none);
            (self.egl.destroy_context)(self.display, self.context);
            (self.egl.terminate)(self.display);
        }
    }
}

impl Gpu {
    /// All functions, loaded separately for each GPU because the table is consumed by it.
    fn functions() -> Result<(Egl, Gles)> {
        let egl_library = open(EGL_LIBRARY)?;
        let gles_library = open(GLES_LIBRARY)?;
        // SAFETY: the symbol has this signature in every EGL implementation.
        let address: unsafe extern "C" fn(*const c_char) -> Handle = unsafe {
            let symbol = libc::dlsym(egl_library, c"eglGetProcAddress".as_ptr());
            ensure!(!symbol.is_null(), "The EGL library is incomplete");
            std::mem::transmute(symbol)
        };
        // Extension functions are only reachable through the EGL lookup.
        let find = |library: Handle| {
            move |name: &CStr| unsafe {
                let symbol = libc::dlsym(library, name.as_ptr());

                if symbol.is_null() {
                    address(name.as_ptr())
                } else {
                    symbol
                }
            }
        };
        // SAFETY: the tables above repeat the signatures of the Khronos headers.
        unsafe {
            Ok((
                Egl::load(find(egl_library))?,
                Gles::load(find(gles_library))?,
            ))
        }
    }

    fn devices() -> Result<Vec<Handle>> {
        let (egl, _) = Self::functions()?;
        let mut devices = [ptr::null_mut(); MAX_DEVICES];
        let mut count = 0;
        // SAFETY: the array has the stated capacity.
        let found =
            unsafe { (egl.query_devices)(MAX_DEVICES as c_int, devices.as_mut_ptr(), &mut count) };
        ensure!(found != 0, "No GPU was found for the guest display");
        Ok(devices[..count.clamp(0, MAX_DEVICES as c_int) as usize].to_vec())
    }

    fn new(device: Handle) -> Result<Self> {
        let (egl, gles) = Self::functions()?;
        let none = ptr::null_mut();
        // SAFETY: attribute lists end with EGL_NONE and every result is checked before use.
        unsafe {
            let display = (egl.platform_display)(EGL_PLATFORM_DEVICE, device, ptr::null());
            ensure!(!display.is_null(), "The GPU has no EGL display");
            ensure!(
                (egl.initialize)(display, ptr::null_mut(), ptr::null_mut()) != 0,
                "The GPU display did not start"
            );
            let extensions = (egl.query_string)(display, EGL_EXTENSIONS);
            ensure!(!extensions.is_null(), "The GPU display has no extensions");
            let extensions = CStr::from_ptr(extensions).to_string_lossy();
            let supports = |name| extensions.split(' ').any(|extension| extension == name);
            ensure!(
                supports(IMPORT_EXTENSION),
                "The GPU driver cannot import guest frames"
            );
            (egl.bind_api)(EGL_OPENGL_ES_API);
            let wanted = [
                EGL_SURFACE_TYPE,
                0,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES2_BIT,
                EGL_NONE,
            ];
            let mut config = none;
            let mut count = 0;
            (egl.choose_config)(display, wanted.as_ptr(), &mut config, 1, &mut count);
            ensure!(count > 0, "The GPU display has no usable format");
            let version = [EGL_CONTEXT_MAJOR_VERSION, 2, EGL_NONE];
            let context = (egl.create_context)(display, config, none, version.as_ptr());
            ensure!(!context.is_null(), "The GPU context did not start");
            ensure!(
                (egl.make_current)(display, none, none, context) != 0,
                "The GPU context cannot run without a window"
            );
            Ok(Self {
                modifiers: supports(MODIFIER_EXTENSION),
                egl,
                gles,
                display,
                context,
            })
        }
    }

    fn select(&self) -> Result<()> {
        let none = ptr::null_mut();
        // SAFETY: both handles belong to this value.
        let current = unsafe { (self.egl.make_current)(self.display, none, none, self.context) };
        ensure!(current != 0, "The GPU context was lost");
        Ok(())
    }
}

/// Imports buffers on whichever GPU accepts them; a laptop may have more than one.
pub struct Importer(Vec<Rc<Gpu>>);

impl Importer {
    pub fn new() -> Result<Self> {
        let mut problem = None;
        let mut contexts = Vec::new();

        for device in Gpu::devices()? {
            match Gpu::new(device) {
                Ok(context) => contexts.push(Rc::new(context)),
                Err(error) => problem = Some(error),
            }
        }
        match problem {
            Some(error) if contexts.is_empty() => Err(error),
            _ => Ok(Self(contexts)),
        }
    }

    pub fn import(&self, meta: &ScanoutDmabufPayload, fds: &[Arc<OwnedFd>]) -> Result<Texture> {
        let mut problem = None;

        for context in &self.0 {
            match Texture::new(context, meta, fds) {
                Ok(texture) => return Ok(texture),
                Err(error) => problem = Some(error),
            }
        }
        Err(problem.unwrap_or_else(|| anyhow::anyhow!("No GPU was found for the guest display")))
    }

    /// Copy one area of the guest's current frame into the texture's memory.
    pub fn read(&self, texture: &mut Texture, area: Area) -> Result<()> {
        texture.read(area)
    }
}

pub struct Texture {
    context: Rc<Gpu>,
    image: Handle,
    texture: c_uint,
    framebuffer: c_uint,
    origin: (u32, u32),
    width: u32,
    height: u32,
    flipped: bool,
    pixels: Vec<u8>,
}

impl Texture {
    fn new(context: &Rc<Gpu>, meta: &ScanoutDmabufPayload, fds: &[Arc<OwnedFd>]) -> Result<Self> {
        const MAX_SIZE: u32 = 16384;
        ensure!(
            (1..=MAX_SIZE).contains(&meta.width)
                && (1..=MAX_SIZE).contains(&meta.height)
                && meta.x.saturating_add(meta.width) <= meta.backing_width.max(meta.width)
                && meta.y.saturating_add(meta.height) <= meta.backing_height.max(meta.height)
                && fds.len() <= EGL_PLANES.len(),
            "Invalid guest frame"
        );
        context.select()?;
        let mut attributes = vec![
            EGL_WIDTH,
            meta.backing_width.max(meta.width) as c_int,
            EGL_HEIGHT,
            meta.backing_height.max(meta.height) as c_int,
            EGL_LINUX_DRM_FOURCC,
            meta.fourcc as c_int,
        ];

        for (plane, fd) in fds.iter().enumerate() {
            let [descriptor, offset, pitch] = EGL_PLANES[plane];
            attributes.extend([descriptor, fd.as_raw_fd()]);
            attributes.extend([offset, meta.offsets[plane] as c_int]);
            attributes.extend([pitch, meta.strides[plane] as c_int]);

            if context.modifiers && meta.modifier != INVALID_MODIFIER {
                let [low, high] = EGL_MODIFIERS[plane];
                attributes.extend([low, meta.modifier as u32 as c_int]);
                attributes.extend([high, (meta.modifier >> u32::BITS) as c_int]);
            }
        }
        attributes.push(EGL_NONE);
        let none = ptr::null_mut();
        // SAFETY: the list is terminated and its descriptors stay open during the call.
        let image = unsafe {
            (context.egl.create_image)(
                context.display,
                none,
                EGL_LINUX_DMA_BUF,
                none,
                attributes.as_ptr(),
            )
        };
        ensure!(!image.is_null(), "The GPU cannot read the guest's frame");
        let mut texture = Self {
            context: context.clone(),
            image,
            texture: 0,
            framebuffer: 0,
            origin: (meta.x, meta.y),
            width: meta.width,
            height: meta.height,
            flipped: meta.y0_top == 0,
            pixels: vec![0; meta.width as usize * meta.height as usize * PIXEL_BYTES],
        };
        let gles = &context.gles;
        // SAFETY: the context is current and the names are freed in drop.
        let status = unsafe {
            (gles.gen_textures)(1, &mut texture.texture);
            (gles.bind_texture)(GL_TEXTURE_2D, texture.texture);
            (gles.parameter)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gles.image_target)(GL_TEXTURE_2D, image);
            (gles.gen_framebuffers)(1, &mut texture.framebuffer);
            (gles.bind_framebuffer)(GL_FRAMEBUFFER, texture.framebuffer);
            (gles.attach)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                texture.texture,
                0,
            );
            (gles.status)(GL_FRAMEBUFFER)
        };
        ensure!(
            status == GL_FRAMEBUFFER_COMPLETE,
            "The GPU cannot copy the guest's frame"
        );
        Ok(texture)
    }

    fn read(&mut self, area: Area) -> Result<()> {
        let area = area.clipped(self.width, self.height);

        if area.is_empty() {
            return Ok(());
        }
        self.context.select()?;
        // Whole rows keep the copy contiguous. Updates count from the top of the picture.
        let first = if self.flipped {
            self.height - area.y - area.height
        } else {
            area.y
        };
        let stride = self.width as usize * PIXEL_BYTES;
        let start = first as usize * stride;
        let rows = &mut self.pixels[start..start + area.height as usize * stride];
        let gles = &self.context.gles;
        // SAFETY: the slice holds exactly this many rows of four-byte pixels.
        unsafe {
            (gles.bind_framebuffer)(GL_FRAMEBUFFER, self.framebuffer);
            (gles.read_pixels)(
                self.origin.0 as c_int,
                (self.origin.1 + first) as c_int,
                self.width as c_int,
                area.height as c_int,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                rows.as_mut_ptr().cast(),
            );
        }
        Ok(())
    }

    pub fn source(&self) -> Source<'_> {
        Source {
            width: self.width,
            height: self.height,
            stride: self.width as usize * PIXEL_BYTES,
            order: Order::Red,
            flipped: self.flipped,
            bytes: &self.pixels,
        }
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        if self.context.select().is_err() {
            return;
        }
        let gles = &self.context.gles;
        // SAFETY: this value owns the names and the image; zero names are ignored.
        unsafe {
            (gles.delete_framebuffers)(1, &self.framebuffer);
            (gles.delete_textures)(1, &self.texture);
            (self.context.egl.destroy_image)(self.context.display, self.image);
        }
    }
}
