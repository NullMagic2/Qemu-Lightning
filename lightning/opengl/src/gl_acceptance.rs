// Module: qemu_lightning.opengl.gl_acceptance
// Purpose: Shared dynamic WGL/GL loader, lifecycle ABI, window/context Scene owner, and pixel verification.
// Created: 2026-12-25
// Architecture: Eliminates duplicated WGL bootstrap, GL function binding, and window readback across
// all five OpenGL acceptance binaries.

use crate::runtime::{flush_stdout_report, sibling_file, verify_loaded_module, wide_slice_to_string};
use crate::win_ffi::{sys, *};
use std::ffi::{c_void, CStr};
use std::ptr::{null, null_mut};

pub const REQUIRED_RENDERER: &str = "zink";

pub fn stage(name: &str) {
    // SAFETY: GetLastError / SetLastError preserve caller error state across diagnostics.
    let prev = unsafe { sys::GetLastError() };
    println!("OPENGL_STAGE={name}");
    flush_stdout_report();
    unsafe { sys::SetLastError(prev) };
}

pub type FnGlGetString = unsafe extern "system" fn(GLenum) -> *const GLubyte;
pub type FnGlViewport = unsafe extern "system" fn(GLint, GLint, GLsizei, GLsizei);
pub type FnGlDisable = unsafe extern "system" fn(GLenum);
pub type FnGlEnable = unsafe extern "system" fn(GLenum);
pub type FnGlClearColor = unsafe extern "system" fn(GLfloat, GLfloat, GLfloat, GLfloat);
pub type FnGlClear = unsafe extern "system" fn(GLbitfield);
pub type FnGlGenLists = unsafe extern "system" fn(GLsizei) -> GLuint;
pub type FnGlNewList = unsafe extern "system" fn(GLuint, GLenum);
pub type FnGlBegin = unsafe extern "system" fn(GLenum);
pub type FnGlVertex3f = unsafe extern "system" fn(GLfloat, GLfloat, GLfloat);
pub type FnGlEnd = unsafe extern "system" fn();
pub type FnGlEndList = unsafe extern "system" fn();
pub type FnGlColor3f = unsafe extern "system" fn(GLfloat, GLfloat, GLfloat);
pub type FnGlCallList = unsafe extern "system" fn(GLuint);
pub type FnGlPushMatrix = unsafe extern "system" fn();
pub type FnGlTranslatef = unsafe extern "system" fn(GLfloat, GLfloat, GLfloat);
pub type FnGlPopMatrix = unsafe extern "system" fn();
pub type FnGlFinish = unsafe extern "system" fn();
pub type FnGlReadBuffer = unsafe extern "system" fn(GLenum);
pub type FnGlReadPixels = unsafe extern "system" fn(GLint, GLint, GLsizei, GLsizei, GLenum, GLenum, *mut c_void);
pub type FnGlGetError = unsafe extern "system" fn() -> GLenum;
pub type FnGlDeleteLists = unsafe extern "system" fn(GLuint, GLsizei);
pub type FnGlEnableClientState = unsafe extern "system" fn(GLenum);
pub type FnGlVertexPointer = unsafe extern "system" fn(GLint, GLenum, GLsizei, *const c_void);
pub type FnGlDrawArrays = unsafe extern "system" fn(GLenum, GLint, GLsizei);
pub type FnGlDrawElements = unsafe extern "system" fn(GLenum, GLsizei, GLenum, *const c_void);

pub type FnWglCreateContext = unsafe extern "system" fn(HDC) -> HGLRC;
pub type FnWglMakeCurrent = unsafe extern "system" fn(HDC, HGLRC) -> BOOL;
pub type FnWglDeleteContext = unsafe extern "system" fn(HGLRC) -> BOOL;
pub type FnWglGetProcAddress = unsafe extern "system" fn(*const u8) -> PROC;
pub type FnChoosePixelFormat = unsafe extern "system" fn(HDC, *const PIXELFORMATDESCRIPTOR) -> INT;
pub type FnSetPixelFormat = unsafe extern "system" fn(HDC, INT, *const PIXELFORMATDESCRIPTOR) -> BOOL;
pub type FnSwapBuffers = unsafe extern "system" fn(HDC) -> BOOL;
pub type FnWglSwapIntervalExt = unsafe extern "system" fn(INT) -> BOOL;
pub type FnWglGetSwapIntervalExt = unsafe extern "system" fn() -> INT;

pub type FnLifecycleShutdown = unsafe extern "system" fn() -> DWORD;
pub type FnLifecycleRecreate = unsafe extern "system" fn() -> DWORD;
pub type FnLifecycleGetStatus = unsafe extern "system" fn(*mut QemuLightningOpenGLStatus) -> DWORD;

pub struct GlApi {
    pub gl_get_string: FnGlGetString,
    pub gl_viewport: FnGlViewport,
    pub gl_disable: FnGlDisable,
    pub gl_enable: FnGlEnable,
    pub gl_clear_color: FnGlClearColor,
    pub gl_clear: FnGlClear,
    pub gl_gen_lists: FnGlGenLists,
    pub gl_new_list: FnGlNewList,
    pub gl_begin: FnGlBegin,
    pub gl_vertex3f: FnGlVertex3f,
    pub gl_end: FnGlEnd,
    pub gl_end_list: FnGlEndList,
    pub gl_color3f: FnGlColor3f,
    pub gl_call_list: FnGlCallList,
    pub gl_push_matrix: FnGlPushMatrix,
    pub gl_translatef: FnGlTranslatef,
    pub gl_pop_matrix: FnGlPopMatrix,
    pub gl_finish: FnGlFinish,
    pub gl_read_buffer: FnGlReadBuffer,
    pub gl_read_pixels: FnGlReadPixels,
    pub gl_get_error: FnGlGetError,
    pub gl_delete_lists: FnGlDeleteLists,
    pub create_context: FnWglCreateContext,
    pub make_current: FnWglMakeCurrent,
    pub delete_context: FnWglDeleteContext,
    pub get_proc_address: FnWglGetProcAddress,
    pub choose_format: FnChoosePixelFormat,
    pub set_format: FnSetPixelFormat,
    pub swap: FnSwapBuffers,
    pub shutdown: Option<FnLifecycleShutdown>,
    pub recreate: Option<FnLifecycleRecreate>,
    pub status: Option<FnLifecycleGetStatus>,
}

/// Resolves a named export from a loaded Windows DLL.
///
/// # Safety
/// `T` must be a `Copy` `unsafe extern "system" fn(...)` matching the DLL export's exact ABI.
pub unsafe fn bind_proc<T: Copy>(module: HMODULE, name_z: &[u8]) -> Option<T> {
    debug_assert_eq!(name_z.last(), Some(&0));
    let addr = sys::GetProcAddress(module, name_z.as_ptr());
    if addr.is_null() {
        let name = CStr::from_bytes_with_nul(name_z)
            .map(|c| c.to_string_lossy())
            .unwrap_or_default();
        eprintln!("Missing required OpenGL export: {name}");
        return None;
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<FARPROC>());
    Some(std::mem::transmute_copy(&addr))
}

/// Resolves a WGL extension pointer via `wglGetProcAddress`, rejecting sentinel values `{0,1,2,3,-1}`.
///
/// # Safety
/// `T` must be a `Copy` `unsafe extern "system" fn(...)` matching the WGL/GL extension signature.
pub unsafe fn bind_wgl_extension<T: Copy>(get_proc: FnWglGetProcAddress, name_z: &[u8]) -> Option<T> {
    debug_assert_eq!(name_z.last(), Some(&0));
    let addr = get_proc(name_z.as_ptr());
    let bits = addr as usize;
    if bits == 0 || bits == 1 || bits == 2 || bits == 3 || bits == usize::MAX {
        let name = CStr::from_bytes_with_nul(name_z)
            .map(|c| c.to_string_lossy())
            .unwrap_or_default();
        eprintln!("Required WGL extension unavailable: {name}");
        return None;
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<PROC>());
    Some(std::mem::transmute_copy(&addr))
}

impl GlApi {
    /// Loads core GL/WGL exports and optional `QemuLightningOpenGL*` lifecycle exports from `module`.
    ///
    /// # Safety
    /// `module` must be a valid `HMODULE` for `opengl32.dll`.
    pub unsafe fn load(module: HMODULE) -> Option<Self> {
        let has_lifecycle = !sys::GetProcAddress(module, b"QemuLightningOpenGLShutdown\0".as_ptr()).is_null();
        let (shutdown, recreate, status) = if has_lifecycle {
            (
                Some(bind_proc(module, b"QemuLightningOpenGLShutdown\0")?),
                Some(bind_proc(module, b"QemuLightningOpenGLRecreate\0")?),
                Some(bind_proc(module, b"QemuLightningOpenGLGetStatus\0")?),
            )
        } else {
            (None, None, None)
        };
        Some(Self {
            gl_get_string: bind_proc(module, b"glGetString\0")?,
            gl_viewport: bind_proc(module, b"glViewport\0")?,
            gl_disable: bind_proc(module, b"glDisable\0")?,
            gl_enable: bind_proc(module, b"glEnable\0")?,
            gl_clear_color: bind_proc(module, b"glClearColor\0")?,
            gl_clear: bind_proc(module, b"glClear\0")?,
            gl_gen_lists: bind_proc(module, b"glGenLists\0")?,
            gl_new_list: bind_proc(module, b"glNewList\0")?,
            gl_begin: bind_proc(module, b"glBegin\0")?,
            gl_vertex3f: bind_proc(module, b"glVertex3f\0")?,
            gl_end: bind_proc(module, b"glEnd\0")?,
            gl_end_list: bind_proc(module, b"glEndList\0")?,
            gl_color3f: bind_proc(module, b"glColor3f\0")?,
            gl_call_list: bind_proc(module, b"glCallList\0")?,
            gl_push_matrix: bind_proc(module, b"glPushMatrix\0")?,
            gl_translatef: bind_proc(module, b"glTranslatef\0")?,
            gl_pop_matrix: bind_proc(module, b"glPopMatrix\0")?,
            gl_finish: bind_proc(module, b"glFinish\0")?,
            gl_read_buffer: bind_proc(module, b"glReadBuffer\0")?,
            gl_read_pixels: bind_proc(module, b"glReadPixels\0")?,
            gl_get_error: bind_proc(module, b"glGetError\0")?,
            gl_delete_lists: bind_proc(module, b"glDeleteLists\0")?,
            create_context: bind_proc(module, b"wglCreateContext\0")?,
            make_current: bind_proc(module, b"wglMakeCurrent\0")?,
            delete_context: bind_proc(module, b"wglDeleteContext\0")?,
            get_proc_address: bind_proc(module, b"wglGetProcAddress\0")?,
            choose_format: bind_proc(module, b"wglChoosePixelFormat\0")?,
            set_format: bind_proc(module, b"wglSetPixelFormat\0")?,
            swap: bind_proc(module, b"wglSwapBuffers\0")?,
            shutdown,
            recreate,
            status,
        })
    }

    pub fn query_status(&self) -> Option<QemuLightningOpenGLStatus> {
        let get_status = self.status?;
        let mut out = QemuLightningOpenGLStatus {
            size: std::mem::size_of::<QemuLightningOpenGLStatus>() as DWORD,
            abi: QL_OPENGL_RUNTIME_ABI,
            ..Default::default()
        };
        let rc = unsafe { get_status(&mut out) };
        if rc == ERROR_SUCCESS {
            Some(out)
        } else {
            None
        }
    }

    pub fn expected_pixel(&self, x: INT, y: INT, red: u8, green: u8, blue: u8) -> bool {
        let mut pixel = [0u8; 4];
        unsafe {
            (self.gl_read_pixels)(
                x,
                y,
                1,
                1,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixel.as_mut_ptr().cast::<c_void>(),
            );
        }
        pixel[0] == red && pixel[1] == green && pixel[2] == blue
    }

    pub fn configure_vsync(&self, requested: INT) -> bool {
        if requested < 0 {
            println!("OPENGL_VSYNC_REQUESTED=default");
            return true;
        }
        println!("OPENGL_VSYNC_REQUESTED={requested}");
        let Some(set_interval): Option<FnWglSwapIntervalExt> =
            (unsafe { bind_wgl_extension(self.get_proc_address, b"wglSwapIntervalEXT\0") })
        else {
            return false;
        };
        let Some(get_interval): Option<FnWglGetSwapIntervalExt> =
            (unsafe { bind_wgl_extension(self.get_proc_address, b"wglGetSwapIntervalEXT\0") })
        else {
            return false;
        };
        stage("set_swap_interval_begin");
        let assigned = unsafe { set_interval(requested) };
        let actual = unsafe { get_interval() };
        stage("set_swap_interval_returned");
        println!("OPENGL_VSYNC_QUERIED={actual}");
        assigned != FALSE && actual == requested
    }

    pub fn verify_zink_renderer(&self) -> bool {
        stage("query_renderer_begin");
        let (renderer_p, vendor_p, version_p) = unsafe {
            (
                (self.gl_get_string)(GL_RENDERER),
                (self.gl_get_string)(GL_VENDOR),
                (self.gl_get_string)(GL_VERSION),
            )
        };
        stage("query_renderer_returned");
        if renderer_p.is_null() || vendor_p.is_null() || version_p.is_null() {
            return false;
        }
        let renderer = unsafe { CStr::from_ptr(renderer_p.cast()) }.to_string_lossy();
        let vendor = unsafe { CStr::from_ptr(vendor_p.cast()) }.to_string_lossy();
        let version = unsafe { CStr::from_ptr(version_p.cast()) }.to_string_lossy();
        println!("GL_VENDOR={vendor}\nGL_RENDERER={renderer}\nGL_VERSION={version}");
        if !renderer.contains(REQUIRED_RENDERER)
            || renderer.contains("llvmpipe")
            || renderer.contains("lavapipe")
        {
            eprintln!("Required native Zink renderer was not selected.");
            return false;
        }
        true
    }
}

pub fn dispatch_messages() -> bool {
    let mut msg = MSG::default();
    for _ in 0..64 {
        if unsafe { sys::PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } == FALSE {
            break;
        }
        if msg.message == WM_QUIT {
            return false;
        }
        unsafe {
            sys::TranslateMessage(&msg);
            sys::DispatchMessageW(&msg);
        }
    }
    true
}

pub fn default_pixel_format() -> PIXELFORMATDESCRIPTOR {
    PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as WORD,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 24,
        cDepthBits: 24,
        iLayerType: PFD_MAIN_PLANE,
        ..Default::default()
    }
}

pub struct Scene {
    pub instance: HINSTANCE,
    pub class_name_w: Vec<u16>,
    pub window: HWND,
    pub dc: HDC,
    pub context: HGLRC,
    pub library: HMODULE,
    pub library_pinned: bool,
    pub api: Option<GlApi>,
    pub registered: bool,
}

impl Scene {
    pub fn new(class_name: &str) -> Self {
        Self {
            instance: unsafe { sys::GetModuleHandleW(null()) },
            class_name_w: to_wide(class_name),
            window: null_mut(),
            dc: null_mut(),
            context: null_mut(),
            library: null_mut(),
            library_pinned: false,
            api: None,
            registered: false,
        }
    }

    pub fn load_packaged_opengl(&mut self) -> bool {
        stage("resolve_module");
        let Ok(filename) = sibling_file("opengl32.dll") else {
            return false;
        };
        println!("GL_REQUESTED_MODULE={}", wide_slice_to_string(&filename));
        stage("load_module_begin");
        self.library = unsafe { sys::LoadLibraryExW(filename.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        stage("load_module_returned");
        if self.library.is_null() {
            return false;
        }
        let Some(api) = (unsafe { GlApi::load(self.library) }) else {
            return false;
        };
        stage("module_exports_bound");
        let Ok(loaded_path) = verify_loaded_module(self.library, &filename) else {
            eprintln!("OpenGL module path does not match the package.");
            return false;
        };
        println!("GL_MODULE={}", wide_slice_to_string(&loaded_path));
        if api.shutdown.is_none() {
            let mut retained: HMODULE = null_mut();
            stage("pin_legacy_module_for_process_lifetime_begin");
            let pinned = unsafe {
                sys::GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, loaded_path.as_ptr(), &mut retained)
            };
            if pinned == FALSE || retained != self.library {
                return false;
            }
            self.library_pinned = true;
        }
        self.api = Some(api);
        true
    }

    pub fn create_window_and_context(
        &mut self,
        width: INT,
        height: INT,
        present: bool,
        z_order: HWND,
        title: &str,
    ) -> bool {
        let Some(api) = self.api.as_ref() else {
            return false;
        };
        let wc = WNDCLASSW {
            style: CS_OWNDC,
            lpfnWndProc: Some(sys::DefWindowProcW),
            hInstance: self.instance,
            lpszClassName: self.class_name_w.as_ptr(),
            ..Default::default()
        };
        stage("register_window_class_begin");
        self.registered = unsafe { sys::RegisterClassW(&wc) } != 0;
        stage("register_window_class_returned");
        if !self.registered {
            return false;
        }

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let full_hd = width == 1920 && height == 1080;
        let style = if full_hd || !present || width < unsafe { sys::GetSystemMetrics(SM_CXMINTRACK) } {
            WS_POPUP
        } else {
            WS_OVERLAPPEDWINDOW
        };
        if unsafe { sys::AdjustWindowRect(&mut rect, style, FALSE) } == FALSE {
            return false;
        }
        let title_w = to_wide(title);
        stage("create_window_begin");
        self.window = unsafe {
            sys::CreateWindowExW(
                WS_EX_NOACTIVATE,
                self.class_name_w.as_ptr(),
                title_w.as_ptr(),
                style | if present { WS_VISIBLE } else { 0 },
                if full_hd { 0 } else { 80 },
                if full_hd { 0 } else { 80 },
                rect.right - rect.left,
                rect.bottom - rect.top,
                null_mut(),
                null_mut(),
                self.instance,
                null_mut(),
            )
        };
        stage("create_window_returned");
        if self.window.is_null() {
            return false;
        }
        if present {
            unsafe {
                sys::SetWindowPos(
                    self.window,
                    z_order,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
                sys::UpdateWindow(self.window);
            }
        }
        stage("get_dc_begin");
        self.dc = unsafe { sys::GetDC(self.window) };
        stage("get_dc_returned");
        if self.dc.is_null() {
            return false;
        }

        let pfd = default_pixel_format();
        stage("choose_pixel_format_begin");
        let index = unsafe { (api.choose_format)(self.dc, &pfd) };
        println!("OPENGL_PIXEL_FORMAT={index}");
        stage("choose_pixel_format_returned");
        if index == 0 {
            return false;
        }
        stage("set_pixel_format_begin");
        let assigned = unsafe { (api.set_format)(self.dc, index, &pfd) };
        stage("set_pixel_format_returned");
        if assigned == FALSE {
            return false;
        }
        stage("create_context_begin");
        self.context = unsafe { (api.create_context)(self.dc) };
        stage("create_context_returned");
        if self.context.is_null() {
            return false;
        }
        stage("make_current_begin");
        let current = unsafe { (api.make_current)(self.dc, self.context) };
        let current_err = unsafe { sys::GetLastError() };
        println!("OPENGL_MAKE_CURRENT={current} ERROR={current_err}");
        stage("make_current_returned");
        if current == FALSE {
            return false;
        }

        let mut client = RECT::default();
        if unsafe { sys::GetClientRect(self.window, &mut client) } == FALSE
            || client.right != width
            || client.bottom != height
        {
            eprintln!("Requested client surface dimensions were not created.");
            return false;
        }
        println!("OPENGL_SURFACE={}x{}", client.right, client.bottom);
        true
    }

    pub fn close_context_and_window(&mut self) -> bool {
        if let Some(api) = self.api.as_ref() {
            if !self.context.is_null() {
                stage("release_current_context_begin");
                let released = unsafe { (api.make_current)(null_mut(), null_mut()) };
                stage("release_current_context_returned");
                if released == FALSE {
                    return false;
                }
                stage("delete_context_begin");
                let deleted = unsafe { (api.delete_context)(self.context) };
                stage("delete_context_returned");
                if deleted == FALSE {
                    return false;
                }
                self.context = null_mut();
            }
        }
        if !self.dc.is_null() {
            stage("release_dc_begin");
            let released = unsafe { sys::ReleaseDC(self.window, self.dc) };
            stage("release_dc_returned");
            if released == 0 {
                return false;
            }
            self.dc = null_mut();
        }
        if !self.window.is_null() {
            stage("destroy_window_begin");
            let destroyed = unsafe { sys::DestroyWindow(self.window) };
            stage("destroy_window_returned");
            if destroyed == FALSE {
                return false;
            }
            self.window = null_mut();
        }
        if self.registered {
            if unsafe { sys::UnregisterClassW(self.class_name_w.as_ptr(), self.instance) } == FALSE {
                return false;
            }
            self.registered = false;
        }
        true
    }

    pub fn close(&mut self) -> bool {
        if !self.close_context_and_window() {
            return false;
        }
        if !self.library.is_null() {
            if self.library_pinned {
                stage("module_retained_until_normal_process_exit");
                self.library = null_mut();
                return true;
            }
            if let Some(shutdown) = self.api.as_ref().and_then(|a| a.shutdown) {
                stage("explicit_runtime_shutdown_begin");
                let result = unsafe { shutdown() };
                stage("explicit_runtime_shutdown_returned");
                if result != ERROR_SUCCESS {
                    unsafe { sys::SetLastError(result) };
                    return false;
                }
            }
            stage("unload_module_begin");
            let unloaded = unsafe { sys::FreeLibrary(self.library) };
            stage("unload_module_returned");
            if unloaded == FALSE {
                return false;
            }
            self.library = null_mut();
        }
        true
    }

    pub fn render_display_list_frame(&self, width: INT, height: INT, present: bool, frame: u32) -> bool {
        let Some(api) = self.api.as_ref() else {
            return false;
        };
        if !api.verify_zink_renderer() {
            return false;
        }
        stage("render_state_begin");
        unsafe {
            (api.gl_viewport)(0, 0, width, height);
            (api.gl_disable)(GL_DITHER);
            (api.gl_enable)(GL_DEPTH_TEST);
            (api.gl_clear_color)(0.0, 0.0, 0.0, 1.0);
        }
        stage("clear_begin");
        unsafe { (api.gl_clear)(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT) };
        stage("clear_returned");
        let list = unsafe { (api.gl_gen_lists)(1) };
        if list == 0 {
            return false;
        }
        stage("compile_display_list_begin");
        unsafe {
            (api.gl_new_list)(list, GL_COMPILE);
            (api.gl_begin)(GL_TRIANGLES);
            (api.gl_vertex3f)(-0.8, -0.8, 0.0);
            (api.gl_vertex3f)(0.8, -0.8, 0.0);
            (api.gl_vertex3f)(0.0, 0.8, 0.0);
            (api.gl_end)();
            (api.gl_end_list)();
        }
        stage("compile_display_list_returned");

        stage("draw_display_lists_begin");
        let red: u8 = if frame % 2 == 0 { 255 } else { 0 };
        let blue: u8 = if frame % 2 == 0 { 0 } else { 255 };
        unsafe {
            (api.gl_color3f)(red as f32 / 255.0, 0.0, blue as f32 / 255.0);
            (api.gl_call_list)(list);
            (api.gl_color3f)(0.0, 1.0, 0.0);
            (api.gl_push_matrix)();
            (api.gl_translatef)(0.0, 0.0, 0.5);
            (api.gl_call_list)(list);
            (api.gl_pop_matrix)();
        }
        stage("draw_display_lists_returned");

        stage("finish_begin");
        unsafe { (api.gl_finish)() };
        stage("finish_returned");
        unsafe { (api.gl_read_buffer)(GL_BACK) };

        stage("readback_begin");
        let pixels = api.expected_pixel(width / 2, height / 2, red, 0, blue)
            && api.expected_pixel(0, 0, 0, 0, 0)
            && api.expected_pixel(3 * width / 4, height / 4, red, 0, blue)
            && api.expected_pixel(3 * width / 4, 3 * height / 4, 0, 0, 0);
        stage("readback_returned");
        let gl_err = unsafe { (api.gl_get_error)() };
        unsafe { (api.gl_delete_lists)(list, 1) };

        let mut presented = true;
        let mut window_pixels = true;
        if present {
            stage("swap_begin");
            presented = unsafe { (api.swap)(self.dc) } != FALSE;
            stage("swap_returned");
            stage("window_pixels_begin");
            window_pixels = observe_published_window_pixels(self.window, width, height, red, 0, blue);
            stage("window_pixels_returned");
        } else {
            stage("swap_skipped_offscreen");
        }
        println!(
            "display_list_depth_pixels={} gl_error=0x{:x} swap={}",
            if pixels { "PASS" } else { "FAIL" },
            gl_err,
            if present {
                if presented { "PASS" } else { "FAIL" }
            } else {
                "SKIPPED_OFFSCREEN"
            }
        );
        println!(
            "published_window_pixels={}",
            if present {
                if window_pixels { "PASS" } else { "FAIL" }
            } else {
                "SKIPPED_OFFSCREEN"
            }
        );
        pixels && gl_err == GL_NO_ERROR && presented && window_pixels
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        if !self.close() {
            eprintln!("Native WGL cleanup did not complete.");
        }
    }
}

pub fn observe_published_window_pixels(
    window: HWND,
    width: INT,
    height: INT,
    red: u8,
    green: u8,
    blue: u8,
) -> bool {
    const PUBLICATION_TIMEOUT_MS: DWORD = 10_000;
    let mut origin = POINT::default();
    if unsafe { sys::ClientToScreen(window, &mut origin) } == FALSE {
        return false;
    }
    let begin = unsafe { sys::GetTickCount() };
    let mut flushed = FALSE;
    let mut center = CLR_INVALID;
    let mut lower = CLR_INVALID;
    let mut upper = CLR_INVALID;
    let mut window_pixels = false;
    let expected = rgb(red, green, blue);
    loop {
        if !dispatch_messages() || unsafe { sys::IsWindow(window) } == FALSE {
            break;
        }
        flushed = unsafe { sys::GdiFlush() };
        let desktop = unsafe { sys::GetDC(null_mut()) };
        if desktop.is_null() {
            break;
        }
        center = unsafe { sys::GetPixel(desktop, origin.x + width / 2, origin.y + height / 2) };
        lower = unsafe { sys::GetPixel(desktop, origin.x + 3 * width / 4, origin.y + height - 1 - height / 4) };
        upper = unsafe { sys::GetPixel(desktop, origin.x + 3 * width / 4, origin.y + height - 1 - 3 * height / 4) };
        unsafe { sys::ReleaseDC(null_mut(), desktop) };
        window_pixels = flushed != FALSE && center == expected && lower == expected && upper == rgb(0, 0, 0);
        if window_pixels || flushed == FALSE {
            break;
        }
        unsafe { sys::Sleep(1) };
        if unsafe { sys::GetTickCount() }.wrapping_sub(begin) >= PUBLICATION_TIMEOUT_MS {
            break;
        }
    }
    let mut placement = POINT::default();
    let placed = unsafe { sys::ClientToScreen(window, &mut placement) };
    println!(
        "WINDOW_GDI_FLUSH={flushed} CENTER={center:08x} LOWER={lower:08x} UPPER={upper:08x} ORIGIN={},{} VALID={placed}",
        placement.x, placement.y
    );
    println!(
        "WINDOW_PUBLICATION_WAIT_MS={}",
        unsafe { sys::GetTickCount() }.wrapping_sub(begin)
    );
    if !window_pixels {
        let sample = POINT {
            x: origin.x + width / 2,
            y: origin.y + height / 2,
        };
        let covering = unsafe { sys::WindowFromPoint(sample) };
        let mut class_buf = [0u16; 128];
        unsafe { sys::GetClassNameW(covering, class_buf.as_mut_ptr(), class_buf.len() as INT) };
        println!(
            "WINDOW_OBSERVER visible={} iconic={} target={:p} covering={:p} class={} exstyle={:08x}",
            unsafe { sys::IsWindowVisible(window) },
            unsafe { sys::IsIconic(window) },
            window,
            covering,
            wide_slice_to_string(&class_buf),
            unsafe { sys::GetWindowLongW(window, GWL_EXSTYLE) } as u32
        );
    }
    window_pixels
}
