//! Module: lightning.guest_vulkan.windows_platform
//! Purpose: Bind a native kernel graphics adapter and issue real D3DKMT Escapes.
//! Created: 2026-12-25
//! Architecture: Pure `#![no_std]` Rust replacement for `windows_platform.cpp`.
//! Owns Win32/D3DKMT/WinMM FFI under `#[cfg(windows)]` with deterministic non-Windows
//! stubs and ABI layout verification tests. Packet validation remains in `windows_transport`.

#[cfg(windows)]
use crate::graphics_adapter_contract::AdapterIdentity;
use crate::graphics_adapter_contract::{
    AdapterInfo, INFO_BYTES, MAGIC as QLGA_MAGIC, VERSION as QLGA_VERSION,
};
#[cfg(windows)]
use crate::transport_contract as wire;
use crate::transport_contract::{
    Header, SyncPoint, HEADER_BYTES, LUID_BYTES, MAX_PAYLOAD_BYTES, MAX_SUBMIT_SYNCS, MAX_TIMELINES,
};
use crate::windows_transport::{
    qlv_connection_call, Connection, VK_ERROR_DEVICE_LOST, VK_ERROR_INITIALIZATION_FAILED,
    VK_ERROR_OUT_OF_HOST_MEMORY, VK_SUCCESS,
};
use core::ffi::c_void;
use core::mem;

pub const VK_ERROR_OUT_OF_DEVICE_MEMORY: i32 = -2;
pub const QLV_NATIVE_JOB_MAGIC: u64 = 0x3142_4f4a_4e4c_5151;
pub const QLV_NATIVE_COMMAND_MAGIC: u64 = 0x3144_4d43_4e4c_5151;
pub const QLV_NATIVE_LAUNCH_MAGIC: u64 = 0x3148_434e_4c4c_5151;
pub const QLV_NATIVE_JOB_VERSION: u32 = 1;
pub const QLV_NATIVE_JOB_STAGE: u32 = 1;
pub const QLV_NATIVE_JOB_CANCEL: u32 = 2;
pub const QLV_NATIVE_JOB_SLOTS: u32 = 64;

pub type D3dkmtHandle = u32;
pub type NtStatus = i32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Luid {
    pub low_part: u32,
    pub high_part: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QlvNativeJobPacket {
    pub magic: u64,
    pub version: u32,
    pub operation: u32,
    pub bytes: u32,
    pub command_bytes: u32,
    pub session: u64,
    pub queue_key: u64,
    pub job: u64,
    pub ring_index: u32,
    pub sync_count: u32,
    pub reserved: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QlvNativeLaunchPacket {
    pub magic: u64,
    pub version: u32,
    pub bytes: u32,
    pub queue_key: u64,
    pub reserved: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QlvNativeCommand {
    pub magic: u64,
    pub version: u32,
    pub bytes: u32,
    pub job: u64,
    pub reserved: u64,
}

#[repr(C)]
pub struct QlvNativeSession {
    pub connection: Connection,
    pub adapter: D3dkmtHandle,
    pub device: D3dkmtHandle,
}

// Frozen WDDM 1.0+ D3DKMT ABI structures (matching d3dkmthk.h on both x86 and x64).
pub const MAX_ENUM_ADAPTERS: usize = 16;
pub const KMTQAITYPE_UMDRIVERPRIVATE: u32 = 0;
pub const D3DKMT_ESCAPE_DRIVERPRIVATE: u32 = 0;
pub const STATUS_INSUFFICIENT_RESOURCES: NtStatus = 0xc000_009a_u32 as NtStatus;
pub const STATUS_DEVICE_BUSY: NtStatus = 0x8000_0011_u32 as NtStatus;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtAdapterInfo {
    pub h_adapter: D3dkmtHandle,
    pub adapter_luid: Luid,
    pub num_of_sources: u32,
    pub b_present_move_regions_preferred: i32,
}

#[repr(C)]
pub struct D3dkmtEnumAdapters2 {
    pub num_adapters: u32,
    pub p_adapters: *mut D3dkmtAdapterInfo,
}

#[repr(C)]
pub struct D3dkmtQueryAdapterInfo {
    pub h_adapter: D3dkmtHandle,
    pub kind: u32,
    pub p_private_driver_data: *mut c_void,
    pub private_driver_data_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtOpenAdapterFromLuid {
    pub adapter_luid: Luid,
    pub h_adapter: D3dkmtHandle,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtCloseAdapter {
    pub h_adapter: D3dkmtHandle,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union D3dkmtCreateDeviceAdapter {
    pub h_adapter: D3dkmtHandle,
    pub p_adapter: *mut c_void,
}

#[repr(C)]
pub struct D3dkmtCreateDevice {
    pub adapter: D3dkmtCreateDeviceAdapter,
    pub flags: u32,
    pub h_device: D3dkmtHandle,
    pub p_command_buffer: *mut c_void,
    pub command_buffer_size: u32,
    pub p_allocation_list: *mut c_void,
    pub allocation_list_size: u32,
    pub p_patch_location_list: *mut c_void,
    pub patch_location_list_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtDestroyDevice {
    pub h_device: D3dkmtHandle,
}

#[repr(C)]
pub struct D3dkmtEscape {
    pub h_adapter: D3dkmtHandle,
    pub h_device: D3dkmtHandle,
    pub kind: u32,
    pub flags: u32,
    pub p_private_driver_data: *mut c_void,
    pub private_driver_data_size: u32,
    pub h_context: D3dkmtHandle,
}

const _: () = assert!(mem::size_of::<Header>() == HEADER_BYTES);
const _: () = assert!(mem::size_of::<Luid>() == LUID_BYTES);
const _: () = assert!(mem::size_of::<QlvNativeJobPacket>() == 64);
const _: () = assert!(mem::size_of::<QlvNativeLaunchPacket>() == 32);
const _: () = assert!(mem::size_of::<QlvNativeCommand>() == 32);
const _: () = assert!(mem::size_of::<D3dkmtAdapterInfo>() == 20);
const _: () = assert!(mem::size_of::<D3dkmtOpenAdapterFromLuid>() == 12);
const _: () = assert!(mem::size_of::<D3dkmtCloseAdapter>() == 4);
const _: () = assert!(mem::size_of::<D3dkmtDestroyDevice>() == 4);

/// Translate a kernel D3DKMT Escape NTSTATUS into the Vulkan native-job error code.
pub const fn map_native_job_status(status: NtStatus) -> i32 {
    if status == STATUS_INSUFFICIENT_RESOURCES {
        VK_ERROR_OUT_OF_HOST_MEMORY
    } else if status == STATUS_DEVICE_BUSY {
        VK_ERROR_OUT_OF_DEVICE_MEMORY
    } else if status < 0 {
        VK_ERROR_DEVICE_LOST
    } else {
        VK_SUCCESS
    }
}

/// Validate private adapter information returned by `D3DKMTQueryAdapterInfo`.
pub const fn adapter_info_header_valid(info: &AdapterInfo) -> bool {
    info.magic == QLGA_MAGIC
        && info.version == QLGA_VERSION
        && info.size == INFO_BYTES
        && info.reserved == 0
}

/// Validate `qlv_native_job_stage` arguments before allocating the Escape packet.
pub const fn valid_job_stage_args(
    context: u64,
    queue_key: u64,
    ring: u32,
    command_bytes: u32,
    has_commands: bool,
    sync_count: u32,
    has_syncs: bool,
) -> bool {
    if context == 0
        || queue_key == 0
        || command_bytes == 0
        || command_bytes % 4 != 0
        || !has_commands
        || (sync_count as usize) > MAX_SUBMIT_SYNCS
        || (sync_count != 0 && !has_syncs)
        || ring >= MAX_TIMELINES
    {
        return false;
    }
    let sync_bytes = (sync_count as usize) * mem::size_of::<SyncPoint>();
    (command_bytes as usize) <= MAX_PAYLOAD_BYTES - sync_bytes
}

/// Validate the reply header returned by the kernel for `QLV_NATIVE_JOB_STAGE`.
pub const fn valid_job_stage_reply(
    packet: &QlvNativeJobPacket,
    expected_session: u64,
    expected_queue_key: u64,
) -> bool {
    packet.magic == QLV_NATIVE_JOB_MAGIC
        && packet.version == QLV_NATIVE_JOB_VERSION
        && packet.operation == QLV_NATIVE_JOB_STAGE
        && packet.bytes == mem::size_of::<QlvNativeJobPacket>() as u32
        && packet.session == expected_session
        && packet.queue_key == expected_queue_key
        && packet.job != 0
        && packet.reserved == 0
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::windows_transport::qlv_connection_open_with_aperture;
    use core::ptr;
    use core::sync::atomic::{AtomicBool, Ordering};

    type Handle = *mut c_void;
    const HEAP_ZERO_MEMORY: u32 = 8;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;
    const WAIT_OBJECT_0: u32 = 0;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

    unsafe extern "system" {
        fn GetProcessHeap() -> Handle;
        fn HeapAlloc(heap: Handle, flags: u32, bytes: usize) -> Handle;
        fn HeapFree(heap: Handle, flags: u32, mem: Handle) -> i32;
        fn OutputDebugStringA(output: *const u8);
        fn GetStdHandle(which: u32) -> Handle;
        fn WriteFile(
            file: Handle,
            buffer: *const c_void,
            bytes: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CreateEventW(
            attributes: Handle,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
        fn LoadLibraryExW(path: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn D3DKMTEnumAdapters2(request: *mut D3dkmtEnumAdapters2) -> NtStatus;
        fn D3DKMTQueryAdapterInfo(request: *const D3dkmtQueryAdapterInfo) -> NtStatus;
        fn D3DKMTOpenAdapterFromLuid(request: *mut D3dkmtOpenAdapterFromLuid) -> NtStatus;
        fn D3DKMTCloseAdapter(request: *const D3dkmtCloseAdapter) -> NtStatus;
        fn D3DKMTCreateDevice(request: *mut D3dkmtCreateDevice) -> NtStatus;
        fn D3DKMTDestroyDevice(request: *const D3dkmtDestroyDevice) -> NtStatus;
        fn D3DKMTEscape(request: *const D3dkmtEscape) -> NtStatus;
    }

    static TIMER_REQUESTED: AtomicBool = AtomicBool::new(false);

    /// Fence and ring waits sleep between host checks. Requesting a 1 ms Windows
    /// timer resolution once per process prevents the default 15.6 ms tick from
    /// turning each wait into most of a 60 Hz frame. Loaded dynamically from
    /// System32 `winmm.dll` so the ICD takes no extra static import dependency.
    fn request_venus_timer_resolution() {
        if TIMER_REQUESTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        const WINMM: [u16; 10] = [
            b'w' as u16,
            b'i' as u16,
            b'n' as u16,
            b'm' as u16,
            b'm' as u16,
            b'.' as u16,
            b'd' as u16,
            b'l' as u16,
            b'l' as u16,
            0,
        ];
        unsafe {
            let module = LoadLibraryExW(
                WINMM.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if !module.is_null() {
                let proc = GetProcAddress(module, b"timeBeginPeriod\0".as_ptr());
                if !proc.is_null() {
                    let begin_period: unsafe extern "system" fn(u32) -> u32 =
                        mem::transmute(proc);
                    let _ = begin_period(1);
                }
            }
        }
    }

    fn native_report(phase: &[u8], status: i32) {
        const PREFIX: &[u8] = b"Lightning native adapter: ";
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut message = [0u8; 192];
        let mut pos = 0usize;
        let mut push = |bytes: &[u8]| {
            for &b in bytes {
                if pos + 1 < message.len() {
                    message[pos] = b;
                    pos += 1;
                }
            }
        };
        push(PREFIX);
        push(phase);
        push(b" (0x");
        let bits = status as u32;
        for shift in (0..8).rev() {
            let nibble = ((bits >> (shift * 4)) & 0xf) as usize;
            push(&[HEX[nibble]]);
        }
        push(b")\n");
        message[pos] = 0;
        unsafe {
            OutputDebugStringA(message.as_ptr());
            let error = GetStdHandle(STD_ERROR_HANDLE);
            if !error.is_null() && error != INVALID_HANDLE_VALUE {
                let mut written = 0u32;
                let _ = WriteFile(
                    error,
                    message.as_ptr().cast(),
                    pos as u32,
                    &mut written,
                    ptr::null_mut(),
                );
            }
        }
    }

    struct KernelAdapterEnumeration {
        adapters: [D3dkmtAdapterInfo; MAX_ENUM_ADAPTERS],
        owned: usize,
    }

    impl KernelAdapterEnumeration {
        fn new() -> Self {
            Self {
                adapters: [D3dkmtAdapterInfo::default(); MAX_ENUM_ADAPTERS],
                owned: 0,
            }
        }

        fn select(&mut self) -> Option<Luid> {
            let mut request = D3dkmtEnumAdapters2 {
                num_adapters: MAX_ENUM_ADAPTERS as u32,
                p_adapters: self.adapters.as_mut_ptr(),
            };
            let status = unsafe { D3DKMTEnumAdapters2(&mut request) };
            if status < 0 {
                native_report(b"kernel adapter enumeration", status);
                return None;
            }
            self.owned = (request.num_adapters as usize).min(MAX_ENUM_ADAPTERS);
            if request.num_adapters == 0 || (request.num_adapters as usize) > MAX_ENUM_ADAPTERS {
                native_report(b"kernel adapter count", VK_ERROR_INITIALIZATION_FAILED);
                return None;
            }
            let mut selected: Option<Luid> = None;
            for index in 0..self.owned {
                let mut identity = AdapterIdentity {
                    magic: 0,
                    version: 0,
                    size: 0,
                    reserved0: 0,
                    luid_low: 0,
                    luid_high: 0,
                    pci_vendor_id: 0,
                    pci_device_id: 0,
                    node_mask: 0,
                    reserved: [0; 3],
                };
                let query = D3dkmtQueryAdapterInfo {
                    h_adapter: self.adapters[index].h_adapter,
                    kind: KMTQAITYPE_UMDRIVERPRIVATE,
                    p_private_driver_data: (&mut identity as *mut AdapterIdentity).cast(),
                    private_driver_data_size: mem::size_of::<AdapterIdentity>() as u32,
                };
                let qstatus = unsafe { D3DKMTQueryAdapterInfo(&query) };
                if qstatus >= 0
                    && unsafe {
                        crate::qlv_native_identity_matches(
                            &identity,
                            self.adapters[index].adapter_luid.low_part,
                            self.adapters[index].adapter_luid.high_part,
                        )
                    } != 0
                {
                    if selected.is_some() {
                        native_report(
                            b"ambiguous kernel Lightning adapters",
                            VK_ERROR_INITIALIZATION_FAILED,
                        );
                        return None;
                    }
                    selected = Some(self.adapters[index].adapter_luid);
                }
            }
            if selected.is_none() {
                native_report(
                    b"no matching kernel Lightning adapter",
                    VK_ERROR_INITIALIZATION_FAILED,
                );
            }
            selected
        }
    }

    impl Drop for KernelAdapterEnumeration {
        fn drop(&mut self) {
            for index in 0..self.owned {
                if self.adapters[index].h_adapter != 0 {
                    let close = D3dkmtCloseAdapter {
                        h_adapter: self.adapters[index].h_adapter,
                    };
                    unsafe {
                        let _ = D3DKMTCloseAdapter(&close);
                    }
                }
            }
        }
    }

    // D3DKMTEscape consumes these bytes before returning. Keep small packets
    // on this call's stack, including a full 64-point signal batch.
    const LOCAL_BYTES: usize = HEADER_BYTES + MAX_SUBMIT_SYNCS * mem::size_of::<SyncPoint>();
    type LocalPacket = mem::MaybeUninit<[u64; LOCAL_BYTES / 8]>;

    unsafe extern "C" fn escape(
        cookie: *mut c_void,
        header: *mut Header,
        input: *const c_void,
        output: *mut c_void,
        output_bytes: usize,
    ) -> i32 {
        let session = &*cookie.cast::<QlvNativeSession>();
        let hdr = &mut *header;
        let payload_bytes = hdr.payload_bytes as usize;
        let storage_bytes = payload_bytes.max(output_bytes);
        if storage_bytes > MAX_PAYLOAD_BYTES {
            return -1;
        }
        let packet_bytes = mem::size_of::<Header>() + storage_bytes;
        let mut local = LocalPacket::uninit();
        let packet = if packet_bytes <= LOCAL_BYTES {
            local.as_mut_ptr().cast::<u8>()
        } else {
            HeapAlloc(GetProcessHeap(), 0, packet_bytes).cast::<u8>()
        };
        if packet.is_null() {
            hdr.status = wire::STATUS_NO_MEMORY;
            return 0;
        }
        packet.cast::<Header>().write(*hdr);
        let payload = packet.add(HEADER_BYTES);
        if payload_bytes != 0 {
            ptr::copy_nonoverlapping(input.cast::<u8>(), payload, payload_bytes);
        }
        // Only the output-only tail has not already been initialized.
        ptr::write_bytes(payload.add(payload_bytes), 0, storage_bytes - payload_bytes);
        let request = D3dkmtEscape {
            h_adapter: session.adapter,
            h_device: session.device,
            kind: D3DKMT_ESCAPE_DRIVERPRIVATE,
            flags: 0,
            p_private_driver_data: packet.cast(),
            private_driver_data_size: packet_bytes as u32,
            h_context: 0,
        };
        let mut status = D3DKMTEscape(&request);
        if status >= 0 {
            let response = packet.cast::<Header>().read();
            if (response.payload_bytes as usize) > output_bytes {
                status = -1;
            } else {
                *hdr = response;
                if response.payload_bytes != 0 {
                    ptr::copy_nonoverlapping(
                        packet.add(mem::size_of::<Header>()),
                        output.cast::<u8>(),
                        response.payload_bytes as usize,
                    );
                }
            }
        }
        if packet_bytes > LOCAL_BYTES {
            let _ = HeapFree(GetProcessHeap(), 0, packet.cast());
        }
        if status < 0 {
            status
        } else {
            0
        }
    }

    unsafe fn native_job_call(
        session: &QlvNativeSession,
        packet: *mut QlvNativeJobPacket,
    ) -> i32 {
        let pkt = &*packet;
        let total = mem::size_of::<QlvNativeJobPacket>()
            + (pkt.sync_count as usize) * mem::size_of::<SyncPoint>()
            + (pkt.command_bytes as usize);
        let request = D3dkmtEscape {
            h_adapter: session.adapter,
            h_device: session.device,
            kind: D3DKMT_ESCAPE_DRIVERPRIVATE,
            flags: 0,
            p_private_driver_data: packet.cast(),
            private_driver_data_size: total as u32,
            h_context: 0,
        };
        map_native_job_status(D3DKMTEscape(&request))
    }

    pub unsafe fn open(
        out: *mut *mut QlvNativeSession,
        luid: *mut [u8; LUID_BYTES],
        aperture_bytes: *mut u64,
    ) -> i32 {
        if out.is_null() || luid.is_null() || aperture_bytes.is_null() {
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        *out = ptr::null_mut();
        *aperture_bytes = 0;
        request_venus_timer_resolution();
        let selected = {
            let mut enumeration = KernelAdapterEnumeration::new();
            match enumeration.select() {
                Some(v) => v,
                None => return VK_ERROR_INITIALIZATION_FAILED,
            }
        };
        let session = HeapAlloc(
            GetProcessHeap(),
            HEAP_ZERO_MEMORY,
            mem::size_of::<QlvNativeSession>(),
        )
        .cast::<QlvNativeSession>();
        if session.is_null() {
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        let mut adapter = D3dkmtOpenAdapterFromLuid {
            adapter_luid: selected,
            h_adapter: 0,
        };
        let status = D3DKMTOpenAdapterFromLuid(&mut adapter);
        if status < 0 {
            native_report(b"D3DKMT open adapter", status);
            close(session);
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        (*session).adapter = adapter.h_adapter;
        let mut information = AdapterInfo {
            magic: 0,
            version: 0,
            size: 0,
            render_protocol_version: 0,
            private_commands: 0,
            maximum_dimension: 0,
            reserved: 0,
        };
        let query = D3dkmtQueryAdapterInfo {
            h_adapter: (*session).adapter,
            kind: KMTQAITYPE_UMDRIVERPRIVATE,
            p_private_driver_data: (&mut information as *mut AdapterInfo).cast(),
            private_driver_data_size: mem::size_of::<AdapterInfo>() as u32,
        };
        let status = D3DKMTQueryAdapterInfo(&query);
        if status < 0 || !adapter_info_header_valid(&information) {
            native_report(b"D3DKMT private adapter information", status);
            close(session);
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        let mut device = D3dkmtCreateDevice {
            adapter: D3dkmtCreateDeviceAdapter {
                p_adapter: ptr::null_mut(),
            },
            flags: 0,
            h_device: 0,
            p_command_buffer: ptr::null_mut(),
            command_buffer_size: 0,
            p_allocation_list: ptr::null_mut(),
            allocation_list_size: 0,
            p_patch_location_list: ptr::null_mut(),
            patch_location_list_size: 0,
        };
        device.adapter.h_adapter = (*session).adapter;
        let status = D3DKMTCreateDevice(&mut device);
        if status < 0 {
            native_report(b"D3DKMT create device", status);
            close(session);
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        (*session).device = device.h_device;
        let mut capacity = 0u64;
        let result = qlv_connection_open_with_aperture(
            &mut (*session).connection,
            session.cast(),
            Some(escape),
            &mut capacity,
        );
        if result != VK_SUCCESS {
            native_report(b"Venus transport connection", result);
            close(session);
            return result;
        }
        ptr::copy_nonoverlapping(
            (&selected as *const Luid).cast::<u8>(),
            (*luid).as_mut_ptr(),
            LUID_BYTES,
        );
        *aperture_bytes = capacity;
        *out = session;
        VK_SUCCESS
    }

    pub unsafe fn close(session: *mut QlvNativeSession) {
        if session.is_null() {
            return;
        }
        if (*session).connection.context != 0 {
            let _ = crate::windows_transport::qlv_connection_close(&mut (*session).connection);
        }
        if (*session).device != 0 {
            let request = D3dkmtDestroyDevice {
                h_device: (*session).device,
            };
            let _ = D3DKMTDestroyDevice(&request);
        }
        if (*session).adapter != 0 {
            let request = D3dkmtCloseAdapter {
                h_adapter: (*session).adapter,
            };
            let _ = D3DKMTCloseAdapter(&request);
        }
        let _ = HeapFree(GetProcessHeap(), 0, session.cast());
    }

    pub unsafe fn job_stage(
        session: *mut QlvNativeSession,
        key: u64,
        ring: u32,
        bytes: u32,
        commands: *const c_void,
        count: u32,
        syncs: *const SyncPoint,
        job: *mut u64,
    ) -> i32 {
        let Some(sess) = session.as_ref() else {
            return VK_ERROR_INITIALIZATION_FAILED;
        };
        if job.is_null()
            || !valid_job_stage_args(
                sess.connection.context,
                key,
                ring,
                bytes,
                !commands.is_null(),
                count,
                !syncs.is_null(),
            )
        {
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        let prefix = (count as usize) * mem::size_of::<SyncPoint>();
        let size = mem::size_of::<QlvNativeJobPacket>() + prefix + (bytes as usize);
        let mut local = LocalPacket::uninit();
        let raw = if size <= LOCAL_BYTES {
            local.as_mut_ptr().cast::<u8>()
        } else {
            HeapAlloc(GetProcessHeap(), 0, size).cast::<u8>()
        };
        if raw.is_null() {
            return VK_ERROR_OUT_OF_HOST_MEMORY;
        }
        let packet = raw.cast::<QlvNativeJobPacket>();
        packet.write(QlvNativeJobPacket {
            magic: QLV_NATIVE_JOB_MAGIC,
            version: QLV_NATIVE_JOB_VERSION,
            operation: QLV_NATIVE_JOB_STAGE,
            bytes: mem::size_of::<QlvNativeJobPacket>() as u32,
            session: sess.connection.context,
            queue_key: key,
            ring_index: ring,
            command_bytes: bytes,
            sync_count: count,
            ..Default::default()
        });
        let payload = raw.add(mem::size_of::<QlvNativeJobPacket>());
        if prefix != 0 {
            ptr::copy_nonoverlapping(syncs.cast::<u8>(), payload, prefix);
        }
        ptr::copy_nonoverlapping(commands.cast::<u8>(), payload.add(prefix), bytes as usize);
        let mut status = native_job_call(sess, packet);
        if status == VK_SUCCESS {
            if !valid_job_stage_reply(&*packet, sess.connection.context, key) {
                status = VK_ERROR_DEVICE_LOST;
            } else {
                *job = (*packet).job;
            }
        }
        if size > LOCAL_BYTES {
            let _ = HeapFree(GetProcessHeap(), 0, raw.cast());
        }
        status
    }

    pub unsafe fn job_cancel(session: *mut QlvNativeSession, key: u64, job: u64) -> i32 {
        let Some(sess) = session.as_ref() else {
            return VK_ERROR_INITIALIZATION_FAILED;
        };
        if sess.connection.context == 0 || key == 0 || job == 0 {
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        let mut packet = QlvNativeJobPacket {
            magic: QLV_NATIVE_JOB_MAGIC,
            version: QLV_NATIVE_JOB_VERSION,
            operation: QLV_NATIVE_JOB_CANCEL,
            bytes: mem::size_of::<QlvNativeJobPacket>() as u32,
            command_bytes: 0,
            session: sess.connection.context,
            queue_key: key,
            job,
            ring_index: 0,
            sync_count: 0,
            reserved: 0,
        };
        native_job_call(sess, &mut packet)
    }

    pub unsafe fn event_create() -> u64 {
        CreateEventW(ptr::null_mut(), 0, 0, ptr::null()) as usize as u64
    }

    pub unsafe fn event_wait(event: u64, milliseconds: u32) -> i32 {
        i32::from(WaitForSingleObject(event as usize as Handle, milliseconds) == WAIT_OBJECT_0)
    }

    pub unsafe fn event_close(event: u64) {
        if event != 0 {
            let _ = CloseHandle(event as usize as Handle);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub unsafe fn open(
        out: *mut *mut QlvNativeSession,
        _luid: *mut [u8; LUID_BYTES],
        aperture_bytes: *mut u64,
    ) -> i32 {
        if !out.is_null() {
            *out = core::ptr::null_mut();
        }
        if !aperture_bytes.is_null() {
            *aperture_bytes = 0;
        }
        VK_ERROR_INITIALIZATION_FAILED
    }

    pub unsafe fn close(_session: *mut QlvNativeSession) {}

    pub unsafe fn job_stage(
        session: *mut QlvNativeSession,
        key: u64,
        ring: u32,
        bytes: u32,
        commands: *const c_void,
        count: u32,
        syncs: *const SyncPoint,
        job: *mut u64,
    ) -> i32 {
        let Some(sess) = session.as_ref() else {
            return VK_ERROR_INITIALIZATION_FAILED;
        };
        if job.is_null()
            || !valid_job_stage_args(
                sess.connection.context,
                key,
                ring,
                bytes,
                !commands.is_null(),
                count,
                !syncs.is_null(),
            )
        {
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        VK_ERROR_DEVICE_LOST
    }

    pub unsafe fn job_cancel(session: *mut QlvNativeSession, key: u64, job: u64) -> i32 {
        let Some(sess) = session.as_ref() else {
            return VK_ERROR_INITIALIZATION_FAILED;
        };
        if sess.connection.context == 0 || key == 0 || job == 0 {
            return VK_ERROR_INITIALIZATION_FAILED;
        }
        VK_ERROR_DEVICE_LOST
    }

    pub unsafe fn event_create() -> u64 {
        0
    }

    pub unsafe fn event_wait(_event: u64, _milliseconds: u32) -> i32 {
        0
    }

    pub unsafe fn event_close(_event: u64) {}
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_open(
    out: *mut *mut QlvNativeSession,
    luid: *mut [u8; LUID_BYTES],
    aperture_bytes: *mut u64,
) -> i32 {
    imp::open(out, luid, aperture_bytes)
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_close(session: *mut QlvNativeSession) {
    imp::close(session)
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_session_context(session: *const QlvNativeSession) -> u64 {
    match session.as_ref() {
        Some(sess) => sess.connection.context,
        None => 0,
    }
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_call(
    session: *mut QlvNativeSession,
    header: *mut Header,
    input: *const c_void,
    output: *mut c_void,
    output_bytes: usize,
) -> i32 {
    let Some(sess) = session.as_ref() else {
        return VK_ERROR_DEVICE_LOST;
    };
    if header.is_null() {
        return VK_ERROR_DEVICE_LOST;
    }
    qlv_connection_call(&sess.connection, header, input, output, output_bytes)
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_job_stage(
    session: *mut QlvNativeSession,
    queue_key: u64,
    ring: u32,
    command_bytes: u32,
    commands: *const c_void,
    sync_count: u32,
    syncs: *const SyncPoint,
    job: *mut u64,
) -> i32 {
    imp::job_stage(
        session,
        queue_key,
        ring,
        command_bytes,
        commands,
        sync_count,
        syncs,
        job,
    )
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_job_cancel(
    session: *mut QlvNativeSession,
    queue_key: u64,
    job: u64,
) -> i32 {
    imp::job_cancel(session, queue_key, job)
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_event_create() -> u64 {
    imp::event_create()
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_event_wait(event: u64, milliseconds: u32) -> i32 {
    imp::event_wait(event, milliseconds)
}

#[no_mangle]
pub unsafe extern "C" fn qlv_native_event_close(event: u64) {
    imp::event_close(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d3dkmt_and_native_job_abi_layouts_match_wdk_contract() {
        assert_eq!(mem::size_of::<QlvNativeJobPacket>(), 64);
        assert_eq!(mem::size_of::<QlvNativeLaunchPacket>(), 32);
        assert_eq!(mem::size_of::<QlvNativeCommand>(), 32);
        assert_eq!(mem::size_of::<Luid>(), LUID_BYTES);
        assert_eq!(mem::size_of::<D3dkmtAdapterInfo>(), 20);
        assert_eq!(mem::size_of::<D3dkmtOpenAdapterFromLuid>(), 12);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(mem::size_of::<D3dkmtEnumAdapters2>(), 16);
            assert_eq!(mem::size_of::<D3dkmtQueryAdapterInfo>(), 24);
            assert_eq!(mem::size_of::<D3dkmtCreateDevice>(), 64);
            assert_eq!(mem::size_of::<D3dkmtEscape>(), 32);
        }
        #[cfg(target_pointer_width = "32")]
        {
            assert_eq!(mem::size_of::<D3dkmtEnumAdapters2>(), 8);
            assert_eq!(mem::size_of::<D3dkmtQueryAdapterInfo>(), 16);
            assert_eq!(mem::size_of::<D3dkmtCreateDevice>(), 36);
            assert_eq!(mem::size_of::<D3dkmtEscape>(), 28);
        }
    }

    #[test]
    fn native_job_status_and_validation_rules_match_cpp_contract() {
        assert_eq!(map_native_job_status(0), VK_SUCCESS);
        assert_eq!(
            map_native_job_status(STATUS_INSUFFICIENT_RESOURCES),
            VK_ERROR_OUT_OF_HOST_MEMORY
        );
        assert_eq!(
            map_native_job_status(STATUS_DEVICE_BUSY),
            VK_ERROR_OUT_OF_DEVICE_MEMORY
        );
        assert_eq!(map_native_job_status(-1), VK_ERROR_DEVICE_LOST);

        assert!(valid_job_stage_args(1, 2, 0, 16, true, 0, false));
        assert!(!valid_job_stage_args(0, 2, 0, 16, true, 0, false));
        assert!(!valid_job_stage_args(1, 0, 0, 16, true, 0, false));
        assert!(!valid_job_stage_args(1, 2, 0, 3, true, 0, false));
        assert!(!valid_job_stage_args(
            1,
            2,
            MAX_TIMELINES,
            16,
            true,
            0,
            false
        ));
        assert!(!valid_job_stage_args(1, 2, 0, 16, true, 1, false));
        assert!(valid_job_stage_args(1, 2, 0, 16, true, 1, true));

        let mut pkt = QlvNativeJobPacket {
            magic: QLV_NATIVE_JOB_MAGIC,
            version: QLV_NATIVE_JOB_VERSION,
            operation: QLV_NATIVE_JOB_STAGE,
            bytes: mem::size_of::<QlvNativeJobPacket>() as u32,
            command_bytes: 16,
            session: 7,
            queue_key: 11,
            job: 99,
            ring_index: 0,
            sync_count: 0,
            reserved: 0,
        };
        assert!(valid_job_stage_reply(&pkt, 7, 11));
        pkt.reserved = 1;
        assert!(!valid_job_stage_reply(&pkt, 7, 11));
        pkt.reserved = 0;
        pkt.job = 0;
        assert!(!valid_job_stage_reply(&pkt, 7, 11));
    }

    #[test]
    fn adapter_info_and_null_session_guards_fail_closed() {
        let mut info = AdapterInfo::new();
        assert!(adapter_info_header_valid(&info));
        info.reserved = 1;
        assert!(!adapter_info_header_valid(&info));

        assert_eq!(unsafe { qlv_native_session_context(core::ptr::null()) }, 0);
        assert_eq!(
            unsafe {
                qlv_native_call(
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    core::ptr::null(),
                    core::ptr::null_mut(),
                    0,
                )
            },
            VK_ERROR_DEVICE_LOST
        );
        assert_eq!(
            unsafe { qlv_native_job_cancel(core::ptr::null_mut(), 1, 1) },
            VK_ERROR_INITIALIZATION_FAILED
        );
        let mut sess = QlvNativeSession {
            connection: Connection {
                context: 5,
                cookie: core::ptr::null_mut(),
                invoke: None,
            },
            adapter: 0,
            device: 0,
        };
        assert_eq!(unsafe { qlv_native_session_context(&sess) }, 5);
        let mut out_job = 0u64;
        assert_eq!(
            unsafe {
                qlv_native_job_stage(
                    &mut sess,
                    1,
                    0,
                    3,
                    core::ptr::null(),
                    0,
                    core::ptr::null(),
                    &mut out_job,
                )
            },
            VK_ERROR_INITIALIZATION_FAILED
        );
    }
}
