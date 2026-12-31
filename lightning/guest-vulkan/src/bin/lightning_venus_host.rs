//! Module: lightning.guest_vulkan.host_server
//! Purpose: Serve one owned QEMU Venus connection outside the device lock.
//! Created: 2026-10-09
//! Architecture: Socket disconnect drops all renderer contexts. It does not
//! establish GPU completion for native jobs. No
//! test guest or unverified application acceleration is claimed. A worker
//! holds an exclusive lock beside its endpoint for its whole life, so a
//! restarted worker (venus-supervise) can replace the socket file a killed
//! one left behind without ever taking a live worker's endpoint.
use lightning_guest_vulkan::{
    transport_contract::MIB_SHIFT, wire_service::WireService, HostOptions,
};
use std::{
    fs,
    io::ErrorKind,
    os::fd::AsRawFd,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    time::Duration,
};
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const RECONNECT_POLL: Duration = Duration::from_millis(10);
const PROC_START_FIELD: usize = 19;
unsafe extern "C" {
    fn qlv_venus_peer_pid(socket: i32) -> i32;
}

/// When compiled via Cargo without `feature = "virgl-abi"` (which links `venus_host_abi.o`
/// directly against `libvirglrenderer.so.1`), resolve `libvirglrenderer.so.1` dynamically via
/// `dlopen` so the binary and its unit tests always link cleanly without build-time virglrenderer.
#[cfg(not(feature = "virgl-abi"))]
mod virgl_dynamic {
    use core::ffi::{c_char, c_int, c_uint, c_void};
    use lightning_guest_vulkan::transport_contract::{MAP_CACHE_CACHED, MAP_CACHE_WRITE_COMBINED};
    use std::sync::OnceLock;

    const RTLD_NOW: c_int = 2;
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
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn qlv_observe_fence(cookie: *mut c_void, context: u32, ring: u32, fence: u64);
    }

    struct Api {
        get_host_memory_properties: unsafe extern "C" fn(u32, *mut u32) -> c_int,
        get_map_info: unsafe extern "C" fn(u32, *mut u32) -> c_int,
        create_blob: unsafe extern "C" fn(*const VirglRendererResourceCreateBlobArgs) -> c_int,
        export_blob: unsafe extern "C" fn(u32, *mut u32, *mut c_int) -> c_int,
        unref: unsafe extern "C" fn(u32),
        attach: unsafe extern "C" fn(c_int, c_int),
        detach: unsafe extern "C" fn(c_int, c_int),
        submit_cmd: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
        create_fence: unsafe extern "C" fn(u32, u32, u32, u64) -> c_int,
        init: unsafe extern "C" fn(*mut c_void, c_int, *mut VirglRendererCallbacks) -> c_int,
        cleanup: unsafe extern "C" fn(*mut c_void),
        get_cap_set: unsafe extern "C" fn(u32, *mut u32, *mut u32),
        fill_caps: unsafe extern "C" fn(u32, u32, *mut c_void),
        context_create: unsafe extern "C" fn(u32, u32, c_uint, *const c_char) -> c_int,
        context_destroy: unsafe extern "C" fn(u32),
    }

    unsafe impl Sync for Api {}
    unsafe impl Send for Api {}

    fn api() -> Option<&'static Api> {
        static CELL: OnceLock<Option<Api>> = OnceLock::new();
        CELL.get_or_init(|| unsafe {
            let handle = dlopen(c"libvirglrenderer.so.1".as_ptr(), RTLD_NOW);
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($name:literal) => {{
                    let ptr = dlsym(handle, $name.as_ptr().cast());
                    if ptr.is_null() {
                        return None;
                    }
                    core::mem::transmute(ptr)
                }};
            }
            Some(Api {
                get_host_memory_properties: sym!(
                    b"virgl_renderer_resource_get_host_memory_properties\0"
                ),
                get_map_info: sym!(b"virgl_renderer_resource_get_map_info\0"),
                create_blob: sym!(b"virgl_renderer_resource_create_blob\0"),
                export_blob: sym!(b"virgl_renderer_resource_export_blob\0"),
                unref: sym!(b"virgl_renderer_resource_unref\0"),
                attach: sym!(b"virgl_renderer_ctx_attach_resource\0"),
                detach: sym!(b"virgl_renderer_ctx_detach_resource\0"),
                submit_cmd: sym!(b"virgl_renderer_submit_cmd\0"),
                create_fence: sym!(b"virgl_renderer_context_create_fence\0"),
                init: sym!(b"virgl_renderer_init\0"),
                cleanup: sym!(b"virgl_renderer_cleanup\0"),
                get_cap_set: sym!(b"virgl_renderer_get_cap_set\0"),
                fill_caps: sym!(b"virgl_renderer_fill_caps\0"),
                context_create: sym!(b"virgl_renderer_context_create_with_flags\0"),
                context_destroy: sym!(b"virgl_renderer_context_destroy\0"),
            })
        })
        .as_ref()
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
        match api() {
            Some(a) => unsafe { (a.get_host_memory_properties)(resource, properties) },
            None => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_cache_mode(resource: u32, mode: *mut u32) -> c_int {
        let Some(a) = api() else { return -1 };
        let mut info = 0u32;
        let result = unsafe { (a.get_map_info)(resource, &mut info) };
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
        let Some(a) = api() else { return -1 };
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
        unsafe { (a.create_blob)(&args) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_export(
        resource: u32,
        kind: *mut u32,
        fd: *mut c_int,
    ) -> c_int {
        match api() {
            Some(a) => unsafe { (a.export_blob)(resource, kind, fd) },
            None => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_destroy(resource: u32) {
        if let Some(a) = api() {
            unsafe { (a.unref)(resource) };
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_attach(context: u32, resource: u32) {
        if let Some(a) = api() {
            unsafe { (a.attach)(context as c_int, resource as c_int) };
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_blob_detach(context: u32, resource: u32) {
        if let Some(a) = api() {
            unsafe { (a.detach)(context as c_int, resource as c_int) };
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_submit(
        context: u32,
        commands: *mut c_void,
        words: u32,
    ) -> c_int {
        match api() {
            Some(a) => unsafe { (a.submit_cmd)(commands, context as c_int, words as c_int) },
            None => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_fence(context: u32, ring: u32, identity: u64) -> c_int {
        match api() {
            Some(a) => unsafe { (a.create_fence)(context, 0, ring, identity) },
            None => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_initialize(cookie: *mut c_void) -> c_int {
        let Some(a) = api() else { return -1 };
        let flags = VIRGL_RENDERER_VENUS
            | VIRGL_RENDERER_NO_VIRGL
            | VIRGL_RENDERER_USE_EXTERNAL_BLOB
            | VIRGL_RENDERER_THREAD_SYNC
            | VIRGL_RENDERER_ASYNC_FENCE_CB
            | VIRGL_RENDERER_RENDER_SERVER;
        unsafe { (a.init)(cookie, flags, core::ptr::addr_of_mut!(CALLBACKS)) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_cleanup(cookie: *mut c_void) {
        if let Some(a) = api() {
            unsafe { (a.cleanup)(cookie) };
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_capset(version: *mut u32, bytes: *mut u32) {
        if let Some(a) = api() {
            unsafe { (a.get_cap_set)(VIRTIO_GPU_CAPSET_VENUS, version, bytes) };
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_caps(
        version: u32,
        output: *mut c_void,
        bytes: u32,
    ) -> c_int {
        let Some(a) = api() else { return -1 };
        let (mut actual_version, mut actual_bytes) = (0u32, 0u32);
        unsafe {
            (a.get_cap_set)(
                VIRTIO_GPU_CAPSET_VENUS,
                &mut actual_version,
                &mut actual_bytes,
            )
        };
        if output.is_null() || version > actual_version || bytes != actual_bytes || bytes == 0 {
            return -1;
        }
        unsafe { (a.fill_caps)(VIRTIO_GPU_CAPSET_VENUS, version, output) };
        0
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_context_create(
        identity: u32,
        name: *const c_char,
        name_bytes: u32,
    ) -> c_int {
        match api() {
            Some(a) => unsafe {
                (a.context_create)(
                    identity,
                    VIRTIO_GPU_CAPSET_VENUS & VIRGL_RENDERER_CONTEXT_FLAG_CAPSET_ID_MASK,
                    name_bytes,
                    name,
                )
            },
            None => -1,
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn qlv_venus_context_destroy(identity: u32) {
        if let Some(a) = api() {
            unsafe { (a.context_destroy)(identity) };
        }
    }
}
struct Peer {
    pid: i32,
    start: String,
}
impl Peer {
    fn read(pid: i32) -> Result<Self, String> {
        let stat =
            fs::read_to_string(format!("/proc/{pid}/stat")).map_err(|error| error.to_string())?;
        let (_, tail) = stat.rsplit_once(')').ok_or("Malformed peer identity")?;
        let fields: Vec<_> = tail.split_whitespace().collect();

        if fields.first() == Some(&"Z") || fields.first() == Some(&"X") {
            return Err("Peer has exited".into());
        }
        Ok(Self {
            pid,
            start: fields
                .get(PROC_START_FIELD)
                .ok_or("Missing peer start time")?
                .to_string(),
        })
    }
    fn alive(&self) -> bool {
        Self::read(self.pid).is_ok_and(|value| value.start == self.start)
    }
}
struct Endpoint {
    path: PathBuf,
    inode: u64,
    device: u64,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path) {
            if metadata.ino() == self.inode && metadata.dev() == self.device {
                let _result = fs::remove_file(&self.path);
            }
        }
    }
}
/// Held for the worker's whole life (the kernel drops it when the process
/// dies, however it dies). Whoever holds it owns the endpoint path.
struct EndpointLock {
    _file: fs::File,
}
fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}
fn lock_endpoint(path: &Path) -> Result<EndpointLock, String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(lock_path(path))
        .map_err(|error| error.to_string())?;

    file.try_lock()
        .map_err(|_| String::from("Another Venus worker owns this endpoint"))?;
    Ok(EndpointLock { _file: file })
}
/// Bind the endpoint while holding its lock. A socket file that exists then
/// was left by a worker that died without cleanup (no live worker holds the
/// lock): replace it. Anything that is not a socket is never removed.
fn bind_endpoint(path: &Path, _lock: &EndpointLock) -> Result<UnixListener, String> {
    match UnixListener::bind(path) {
        Ok(listener) => Ok(listener),
        Err(error) if error.kind() == ErrorKind::AddrInUse => {
            let stale = fs::symlink_metadata(path).map_err(|error| error.to_string())?;

            if !stale.file_type().is_socket() {
                return Err(error.to_string());
            }
            eprintln!("Replacing the stale Venus endpoint of a worker that died");
            fs::remove_file(path).map_err(|error| error.to_string())?;
            UnixListener::bind(path).map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}
fn serve(path: &Path, persistent: bool, options: HostOptions) -> Result<(), String> {
    let parent = path.parent().ok_or("Socket has no parent")?;
    let metadata = fs::metadata(parent).map_err(|error| error.to_string())?;

    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err("Venus socket requires a private parent directory".into());
    }
    // A live worker's socket is never removed: a second worker must not steal
    // its endpoint or erase a file it does not own. Only the lock holder binds.
    let lock = lock_endpoint(path)?;
    let listener = bind_endpoint(path, &lock)?;
    let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    let _endpoint = Endpoint {
        path: path.into(),
        inode: metadata.ino(),
        device: metadata.dev(),
    };
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())?;
    let mut peer: Option<Peer> = None;
    let mut generation = 1;

    loop {
        if peer.as_ref().is_some_and(|peer| !peer.alive()) {
            return Ok(());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(value) => value,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(RECONNECT_POLL);
                continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        let actual = Peer::read(unsafe { qlv_venus_peer_pid(stream.as_raw_fd()) })?;

        if peer
            .as_ref()
            .is_some_and(|peer| peer.pid != actual.pid || peer.start != actual.start)
        {
            continue; // A second process cannot take over an owned VM worker.
        }
        peer = Some(actual);
        stream
            .set_write_timeout(Some(WRITE_TIMEOUT))
            .map_err(|error| error.to_string())?;
        let mut service = WireService::open(generation, options)?;
        let result = service.serve(&mut stream);
        drop(service); // Drop all old contexts before initializing the next owner.
        if !persistent {
            return result;
        }
        if let Err(error) = result {
            eprintln!("Venus connection revoked: {error}");
        }
        generation = generation
            .checked_add(1)
            .ok_or("Connection generation exhausted")?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
    }
}
const USAGE: &str = "Usage: lightning-venus-host --socket PRIVATE_ENDPOINT [--persistent] \
                     [--aperture-mib N] [--blob-budget-mib M]";

/// The aperture must equal QEMU's aperture-mib (stage-3 D7); both default to
/// today's 512 MiB, and the bounded blob budget to 4096 MiB.
fn parse(args: Vec<std::ffi::OsString>) -> Result<(PathBuf, bool, HostOptions), String> {
    let mut socket = None;
    let mut persistent = false;
    let mut options = HostOptions::default();
    let mut args = args.into_iter();
    let mib = |value: Option<std::ffi::OsString>| -> Result<u64, String> {
        value
            .and_then(|value| value.into_string().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .and_then(|value| value.checked_mul(1 << MIB_SHIFT))
            .filter(|bytes| *bytes != 0)
            .ok_or_else(|| USAGE.to_string())
    };

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--socket") if socket.is_none() => {
                socket = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            Some("--persistent") => persistent = true,
            Some("--aperture-mib") => options.aperture_bytes = mib(args.next())?,
            Some("--blob-budget-mib") => options.blob_budget_bytes = mib(args.next())?,
            _ => return Err(USAGE.into()),
        }
    }
    Ok((socket.ok_or(USAGE)?, persistent, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn private_directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        directory
    }
    #[test]
    fn a_dead_workers_socket_is_replaced() {
        let directory = private_directory("venus-endpoint-stale");
        let path = directory.join("venus.sock");
        // A worker killed without cleanup: its socket file stays, its lock is gone.
        drop(UnixListener::bind(&path).unwrap());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_socket());
        assert!(UnixListener::bind(&path).is_err());
        let lock = lock_endpoint(&path).unwrap();
        let listener = bind_endpoint(&path, &lock).unwrap();
        let _client = UnixStream::connect(&path).unwrap();
        assert!(listener.accept().is_ok());
        fs::remove_dir_all(&directory).unwrap();
    }
    #[test]
    fn a_live_workers_endpoint_is_never_taken() {
        let directory = private_directory("venus-endpoint-live");
        let path = directory.join("venus.sock");
        let lock = lock_endpoint(&path).unwrap();
        let _listener = bind_endpoint(&path, &lock).unwrap();
        // A second worker cannot get the lock, so it never touches the socket.
        assert!(lock_endpoint(&path).is_err());
        assert!(UnixStream::connect(&path).is_ok());
        drop(lock);
        fs::remove_dir_all(&directory).unwrap();
    }
    #[test]
    fn a_non_socket_path_is_never_removed() {
        let directory = private_directory("venus-endpoint-file");
        let path = directory.join("venus.sock");
        fs::write(&path, b"not a socket").unwrap();
        let lock = lock_endpoint(&path).unwrap();
        assert!(bind_endpoint(&path, &lock).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"not a socket");
        fs::remove_dir_all(&directory).unwrap();
    }
}

#[cfg(target_os = "linux")]
fn raise_nofile_limit() {
    #[repr(C)]
    struct RLimit {
        rlim_cur: u64,
        rlim_max: u64,
    }
    const RLIMIT_NOFILE: i32 = 7;
    unsafe extern "C" {
        fn getrlimit(resource: i32, rlim: *mut RLimit) -> i32;
        fn setrlimit(resource: i32, rlim: *const RLimit) -> i32;
    }
    unsafe {
        let mut rlim = RLimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if getrlimit(RLIMIT_NOFILE, &mut rlim) == 0 {
            let target = rlim.rlim_max.min(524_288).max(rlim.rlim_cur);
            if target > rlim.rlim_cur {
                rlim.rlim_cur = target;
                let _ = setrlimit(RLIMIT_NOFILE, &rlim);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn raise_nofile_limit() {}

fn main() {
    raise_nofile_limit();
    // A private backend is selected only inside this isolated renderer worker.
    // Explicit operator Vulkan selection takes priority over a packaged backend.
    if std::env::var_os("VK_DRIVER_FILES").is_none() && std::env::var_os("VK_ICD_FILENAMES").is_none() {
        if let Some(manifest) = std::env::current_exe().ok().and_then(|path| {
            Some(path.parent()?.parent()?.join("share/lightning-vulkan/radeon_icd.json"))
        }).filter(|path| path.is_file()) {
            std::env::set_var("VK_DRIVER_FILES", manifest);
            std::env::set_var("RADV_LIGHTNING_TIR16", "true");
        }
    }

    // The packaged worker never depends on the original build directory.
    if std::env::var_os("RENDER_SERVER_EXEC_PATH").is_none() {
        match std::env::current_exe().ok().and_then(|path| {
            path.parent()?
                .parent()
                .map(|root| root.join("tools/virgl_render_server"))
        }) {
            Some(server) if server.is_file() => {
                std::env::set_var("RENDER_SERVER_EXEC_PATH", server)
            }
            _ => {
                eprintln!("Matching private virgl_render_server is missing");
                std::process::exit(1);
            }
        }
    }
    let result = parse(std::env::args_os().skip(1).collect())
        .and_then(|(socket, persistent, options)| serve(&socket, persistent, options));

    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
