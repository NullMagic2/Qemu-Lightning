//! Module: lightning.guest_vulkan.venus_host_abi
//! Purpose: Pure-Rust Linux POSIX FD-passing IPC and `libvirglrenderer` Venus FFI bridge.
//! Created: 2026-12-24
//! Architecture: Replaces legacy C `venus_ipc.c` and `venus_abi.c` with zero C compilation.
//! Linked into the production `lightning-venus-host` binary and `venus-service-tests`,
//! leaving `host_retirement_abi.rs` free to supply deterministic mock callbacks.

use core::ffi::{c_int, c_void};
#[cfg(feature = "virgl-abi")]
use core::ffi::{c_char, c_uint};
#[cfg(feature = "virgl-abi")]
use lightning_contracts::transport::{MAP_CACHE_CACHED, MAP_CACHE_WRITE_COMBINED};

// ---- POSIX UNIX socket peer credentials & SCM_RIGHTS FD passing (replaces venus_ipc.c) ----

const SOL_SOCKET: c_int = 1;
const SO_PEERCRED: c_int = 17;
const SCM_RIGHTS: c_int = 1;
const MSG_NOSIGNAL: c_int = 0x4000;
const EINVAL: c_int = 22;
const EINTR: c_int = 4;

#[repr(C)]
struct Ucred {
    pid: i32,
    uid: u32,
    gid: u32,
}

#[repr(C)]
struct IoVec {
    iov_base: *mut c_void,
    iov_len: usize,
}

#[repr(C)]
struct MsgHdr {
    msg_name: *mut c_void,
    msg_namelen: u32,
    msg_iov: *mut IoVec,
    msg_iovlen: usize,
    msg_control: *mut c_void,
    msg_controllen: usize,
    msg_flags: c_int,
}

#[repr(C)]
struct CmsgHdr {
    cmsg_len: usize,
    cmsg_level: c_int,
    cmsg_type: c_int,
}

#[repr(C, align(8))]
struct ControlBuf {
    header: CmsgHdr,
    fd: c_int,
    _pad: c_int,
}

const _: () = assert!(core::mem::size_of::<CmsgHdr>() == 16);
const _: () = assert!(core::mem::size_of::<ControlBuf>() == 24);

unsafe extern "C" {
    fn __errno_location() -> *mut c_int;
    fn getsockopt(
        sockfd: c_int,
        level: c_int,
        optname: c_int,
        optval: *mut c_void,
        optlen: *mut u32,
    ) -> c_int;
    fn sendmsg(sockfd: c_int, msg: *const MsgHdr, flags: c_int) -> isize;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlv_venus_peer_pid(socket: c_int) -> c_int {
    let mut cred = Ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = core::mem::size_of::<Ucred>() as u32;
    let rc = unsafe {
        getsockopt(
            socket,
            SOL_SOCKET,
            SO_PEERCRED,
            (&mut cred as *mut Ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 || len as usize != core::mem::size_of::<Ucred>() || cred.pid <= 0 {
        return -1;
    }
    cred.pid
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlv_venus_send_fd(
    socket: c_int,
    bytes: *const u8,
    count: usize,
    descriptor: c_int,
) -> isize {
    if bytes.is_null() || count == 0 || descriptor < 0 {
        unsafe { *__errno_location() = EINVAL };
        return -1;
    }
    let mut iov = IoVec {
        iov_base: bytes.cast_mut().cast(),
        iov_len: count,
    };
    let mut control = ControlBuf {
        header: CmsgHdr {
            cmsg_len: core::mem::size_of::<CmsgHdr>() + core::mem::size_of::<c_int>(),
            cmsg_level: SOL_SOCKET,
            cmsg_type: SCM_RIGHTS,
        },
        fd: descriptor,
        _pad: 0,
    };
    let msg = MsgHdr {
        msg_name: core::ptr::null_mut(),
        msg_namelen: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: (&mut control as *mut ControlBuf).cast(),
        msg_controllen: core::mem::size_of::<ControlBuf>(),
        msg_flags: 0,
    };
    loop {
        let result = unsafe { sendmsg(socket, &msg, MSG_NOSIGNAL) };
        if result < 0 && unsafe { *__errno_location() } == EINTR {
            continue;
        }
        return result;
    }
}

// ---- libvirglrenderer Venus C ABI bindings (replaces venus_abi.c) ----

pub const VIRGL_RENDERER_BLOB_FD_TYPE_DMABUF: u32 = 0x0001;
pub const VIRGL_RENDERER_BLOB_FD_TYPE_SHM: u32 = 0x0003;

#[unsafe(no_mangle)]
pub extern "C" fn qlv_venus_fd_is_shared(kind: u32) -> bool {
    kind == VIRGL_RENDERER_BLOB_FD_TYPE_SHM
}

#[unsafe(no_mangle)]
pub extern "C" fn qlv_venus_fd_is_dmabuf(kind: u32) -> bool {
    kind == VIRGL_RENDERER_BLOB_FD_TYPE_DMABUF
}

#[cfg(feature = "virgl-abi")]
mod virgl_abi {
    use super::*;

    const VIRTIO_GPU_CAPSET_VENUS: u32 = 4;
    const VIRGL_RENDERER_CALLBACKS_VERSION: c_int = 4;
    const VIRGL_RENDERER_THREAD_SYNC: c_int = 2;
    const VIRGL_RENDERER_USE_EXTERNAL_BLOB: c_int = 1 << 5;
    const VIRGL_RENDERER_VENUS: c_int = 1 << 6;
    const VIRGL_RENDERER_NO_VIRGL: c_int = 1 << 7;
    const VIRGL_RENDERER_ASYNC_FENCE_CB: c_int = 1 << 8;
    const VIRGL_RENDERER_RENDER_SERVER: c_int = 1 << 9;
    const VIRGL_RENDERER_CONTEXT_FLAG_CAPSET_ID_MASK: u32 = 0xff;
    const VIRGL_RENDERER_BLOB_MEM_HOST3D: u32 = 0x0002;
    const VIRGL_RENDERER_BLOB_FLAG_USE_MAPPABLE: u32 = 0x0001;
    const VIRGL_RENDERER_BLOB_FLAG_USE_SHAREABLE: u32 = 0x0002;
    const VIRGL_RENDERER_MAP_CACHE_CACHED: u32 = 0x01;
    const VIRGL_RENDERER_MAP_CACHE_WC: u32 = 0x03;

    #[repr(C)]
    struct VirglRendererCallbacks {
        version: c_int,
        write_fence: Option<unsafe extern "C" fn(*mut c_void, u32)>,
        create_gl_context:
            Option<unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> *mut c_void>,
        destroy_gl_context: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
        make_current: Option<unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> c_int>,
        get_drm_fd: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
        write_context_fence: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u64)>,
        get_server_fd: Option<unsafe extern "C" fn(*mut c_void, u32) -> c_int>,
        get_egl_display: Option<unsafe extern "C" fn(*mut c_void) -> *mut c_void>,
    }

    #[repr(C)]
    struct VirglRendererResourceCreateBlobArgs {
        res_handle: u32,
        ctx_id: u32,
        blob_mem: u32,
        blob_flags: u32,
        blob_id: u64,
        size: u64,
        iovecs: *const c_void,
        num_iovs: u32,
    }

    unsafe extern "C" {
        fn qlv_observe_fence(cookie: *mut c_void, context: u32, ring: u32, fence: u64);
        fn virgl_renderer_resource_get_host_memory_properties(
            res_handle: u32,
            properties: *mut u32,
        ) -> c_int;
        fn virgl_renderer_resource_get_map_info(res_handle: u32, map_info: *mut u32) -> c_int;
        fn virgl_renderer_resource_create_blob(
            args: *const VirglRendererResourceCreateBlobArgs,
        ) -> c_int;
        fn virgl_renderer_resource_export_blob(
            res_id: u32,
            fd_type: *mut u32,
            fd: *mut c_int,
        ) -> c_int;
        fn virgl_renderer_resource_unref(res_handle: u32);
        fn virgl_renderer_ctx_attach_resource(ctx_id: c_int, res_handle: c_int);
        fn virgl_renderer_ctx_detach_resource(ctx_id: c_int, res_handle: c_int);
        fn virgl_renderer_submit_cmd(buffer: *mut c_void, ctx_id: c_int, ndw: c_int) -> c_int;
        fn virgl_renderer_context_create_fence(
            ctx_id: u32,
            flags: u32,
            ring_idx: u32,
            fence_id: u64,
        ) -> c_int;
        fn virgl_renderer_init(
            cookie: *mut c_void,
            flags: c_int,
            cb: *mut VirglRendererCallbacks,
        ) -> c_int;
        fn virgl_renderer_cleanup(cookie: *mut c_void);
        fn virgl_renderer_get_cap_set(set: u32, max_ver: *mut u32, max_size: *mut u32);
        fn virgl_renderer_fill_caps(set: u32, version: u32, caps: *mut c_void);
        fn virgl_renderer_context_create_with_flags(
            ctx_id: u32,
            ctx_flags: u32,
            nlen: c_uint,
            name: *const c_char,
        ) -> c_int;
        fn virgl_renderer_context_destroy(handle: u32);
    }

    unsafe extern "C" fn observe_fence(cookie: *mut c_void, fence: u32) {
        unsafe { qlv_observe_fence(cookie, 0, 0, u64::from(fence)) };
    }

    unsafe extern "C" fn observe_context_fence(
        cookie: *mut c_void,
        context: u32,
        ring: u32,
        fence: u64,
    ) {
        unsafe { qlv_observe_fence(cookie, context, ring, fence) };
    }

    static mut CALLBACKS: VirglRendererCallbacks = VirglRendererCallbacks {
        version: VIRGL_RENDERER_CALLBACKS_VERSION,
        write_fence: Some(observe_fence),
        create_gl_context: None,
        destroy_gl_context: None,
        make_current: None,
        get_drm_fd: None,
        write_context_fence: Some(observe_context_fence),
        get_server_fd: None,
        get_egl_display: None,
    };

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_memory_properties(
        resource: u32,
        properties: *mut u32,
    ) -> c_int {
        unsafe { virgl_renderer_resource_get_host_memory_properties(resource, properties) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_cache_mode(resource: u32, mode: *mut u32) -> c_int {
        let mut info = 0u32;
        let result = unsafe { virgl_renderer_resource_get_map_info(resource, &mut info) };
        if result != 0 {
            return result;
        }
        match info {
            VIRGL_RENDERER_MAP_CACHE_CACHED => {
                unsafe { *mode = MAP_CACHE_CACHED };
                0
            }
            VIRGL_RENDERER_MAP_CACHE_WC => {
                unsafe { *mode = MAP_CACHE_WRITE_COMBINED };
                0
            }
            _ => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_memory_create(
        context: u32,
        resource: u32,
        blob_id: u64,
        bytes: u64,
        mappable: bool,
        shareable: bool,
    ) -> c_int {
        let args = VirglRendererResourceCreateBlobArgs {
            res_handle: resource,
            ctx_id: context,
            blob_mem: VIRGL_RENDERER_BLOB_MEM_HOST3D,
            blob_flags: if mappable {
                VIRGL_RENDERER_BLOB_FLAG_USE_MAPPABLE
            } else {
                0
            } | if shareable {
                VIRGL_RENDERER_BLOB_FLAG_USE_SHAREABLE
            } else {
                0
            },
            blob_id,
            size: bytes,
            iovecs: core::ptr::null(),
            num_iovs: 0,
        };
        unsafe { virgl_renderer_resource_create_blob(&args) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_export(
        resource: u32,
        kind: *mut u32,
        fd: *mut c_int,
    ) -> c_int {
        unsafe { virgl_renderer_resource_export_blob(resource, kind, fd) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_destroy(resource: u32) {
        unsafe { virgl_renderer_resource_unref(resource) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_attach(context: u32, resource: u32) {
        unsafe { virgl_renderer_ctx_attach_resource(context as c_int, resource as c_int) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_detach(context: u32, resource: u32) {
        unsafe { virgl_renderer_ctx_detach_resource(context as c_int, resource as c_int) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_submit(
        context: u32,
        commands: *mut c_void,
        words: u32,
    ) -> c_int {
        unsafe { virgl_renderer_submit_cmd(commands, context as c_int, words as c_int) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_fence(context: u32, ring: u32, identity: u64) -> c_int {
        unsafe { virgl_renderer_context_create_fence(context, 0, ring, identity) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_initialize(cookie: *mut c_void) -> c_int {
        let flags = VIRGL_RENDERER_VENUS
            | VIRGL_RENDERER_NO_VIRGL
            | VIRGL_RENDERER_USE_EXTERNAL_BLOB
            | VIRGL_RENDERER_THREAD_SYNC
            | VIRGL_RENDERER_ASYNC_FENCE_CB
            | VIRGL_RENDERER_RENDER_SERVER;
        unsafe { virgl_renderer_init(cookie, flags, core::ptr::addr_of_mut!(CALLBACKS)) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_cleanup(cookie: *mut c_void) {
        unsafe { virgl_renderer_cleanup(cookie) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_capset(version: *mut u32, bytes: *mut u32) {
        unsafe { virgl_renderer_get_cap_set(VIRTIO_GPU_CAPSET_VENUS, version, bytes) };
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_caps(
        version: u32,
        output: *mut c_void,
        bytes: u32,
    ) -> c_int {
        let (mut actual_version, mut actual_bytes) = (0u32, 0u32);
        unsafe {
            virgl_renderer_get_cap_set(
                VIRTIO_GPU_CAPSET_VENUS,
                &mut actual_version,
                &mut actual_bytes,
            )
        };
        if output.is_null() || version > actual_version || bytes != actual_bytes || bytes == 0 {
            return -1;
        }
        unsafe { virgl_renderer_fill_caps(VIRTIO_GPU_CAPSET_VENUS, version, output) };
        0
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_context_create(
        identity: u32,
        name: *const c_char,
        name_bytes: u32,
    ) -> c_int {
        unsafe {
            virgl_renderer_context_create_with_flags(
                identity,
                VIRTIO_GPU_CAPSET_VENUS & VIRGL_RENDERER_CONTEXT_FLAG_CAPSET_ID_MASK,
                name_bytes,
                name,
            )
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_context_destroy(identity: u32) {
        unsafe { virgl_renderer_context_destroy(identity) };
    }
}

#[cfg(feature = "virgl-abi")]
pub use virgl_abi::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn peer_pid_and_send_fd_work_on_unix_socketpair() {
        let (a, b) = UnixStream::pair().unwrap();
        let pid = unsafe { qlv_venus_peer_pid(a.as_raw_fd()) };
        assert_eq!(pid as u32, std::process::id());
        let payload = b"FD";
        let sent = unsafe {
            qlv_venus_send_fd(a.as_raw_fd(), payload.as_ptr(), payload.len(), b.as_raw_fd())
        };
        assert_eq!(sent, payload.len() as isize);
        assert_eq!(
            unsafe { qlv_venus_send_fd(a.as_raw_fd(), core::ptr::null(), 1, b.as_raw_fd()) },
            -1
        );
        assert!(qlv_venus_fd_is_shared(VIRGL_RENDERER_BLOB_FD_TYPE_SHM));
        assert!(qlv_venus_fd_is_dmabuf(VIRGL_RENDERER_BLOB_FD_TYPE_DMABUF));
        assert!(!qlv_venus_fd_is_dmabuf(VIRGL_RENDERER_BLOB_FD_TYPE_SHM));
    }
}
