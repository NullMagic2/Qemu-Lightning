//! Module: lightning.direct3d12_umd.public_device_probe
//! Purpose: Public Windows runtime check. No private UMD entry point or WARP fallback.
//! Created: 2026-12-25 (ported from `native_public_device_probe.c`)
//! Architecture: Enumerates DXGI 1.1 hardware adapters, queries the registered
//! DX12 UMD filename via D3DKMT, and verifies `D3D12CreateDevice(..., 11_0)`.
use std::process::ExitCode;

pub const LIGHTNING_VENDOR_ID: u32 = 0x1234;
pub const LIGHTNING_DEVICE_ID: u32 = 0x11F1;
pub const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

pub fn is_lightning_hardware_adapter(
    vendor_id: u32,
    device_id: u32,
    flags: u32,
    description: &str,
) -> bool {
    if (flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 {
        return false;
    }
    (vendor_id == LIGHTNING_VENDOR_ID && device_id == LIGHTNING_DEVICE_ID)
        || description.contains("Lightning")
}

pub fn utf16_nul_to_string(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
    const D3D_FEATURE_LEVEL_11_0: u32 = 0xB000;
    const KMTQAITYPE_UMDRIVERNAME: u32 = 1;
    const KMTUMDVERSION_DX12: u32 = 4;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IDXGI_FACTORY1: Guid = Guid {
        data1: 0x770a_ae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };
    const IID_ID3D12_DEVICE: Guid = Guid {
        data1: 0x1898_19f1,
        data2: 0x1db6,
        data3: 0x4b57,
        data4: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    struct DxgiAdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        adapter_luid: Luid,
        flags: u32,
    }

    #[repr(C)]
    struct D3dkmtOpenAdapterFromLuid {
        adapter_luid: Luid,
        h_adapter: u32,
    }

    #[repr(C)]
    struct D3dkmtUmdFilenameInfo {
        version: u32,
        umd_file_name: [u16; 260],
    }

    #[repr(C)]
    struct D3dkmtQueryAdapterInfo {
        h_adapter: u32,
        query_type: u32,
        private_driver_data: *mut c_void,
        private_driver_data_size: u32,
    }

    #[repr(C)]
    struct D3dkmtCloseAdapter {
        h_adapter: u32,
    }

    const _: () = {
        assert!(size_of::<D3dkmtOpenAdapterFromLuid>() == 12);
        assert!(size_of::<D3dkmtUmdFilenameInfo>() == 524);
        assert!(size_of::<D3dkmtQueryAdapterInfo>() == 24);
        assert!(size_of::<D3dkmtCloseAdapter>() == 4);
    };

    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    fn load_sys32(name: &str) -> *mut c_void {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }
    }

    unsafe fn com_release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        let vtbl = unsafe { *(obj as *const *const *const c_void) };
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { core::mem::transmute(*vtbl.add(2)) };
        unsafe { release(obj) };
    }

    fn report_umd(luid: Luid) {
        let module = load_sys32("gdi32.dll");
        if module.is_null() {
            println!("DX12_DISCOVERY missing system KMT procedures");
            return;
        }
        let open_p = unsafe { GetProcAddress(module, b"D3DKMTOpenAdapterFromLuid\0".as_ptr()) };
        let query_p = unsafe { GetProcAddress(module, b"D3DKMTQueryAdapterInfo\0".as_ptr()) };
        let close_p = unsafe { GetProcAddress(module, b"D3DKMTCloseAdapter\0".as_ptr()) };
        if open_p.is_null() || query_p.is_null() || close_p.is_null() {
            println!("DX12_DISCOVERY missing system KMT procedures");
            unsafe { FreeLibrary(module) };
            return;
        }
        type OpenFn = unsafe extern "system" fn(*mut D3dkmtOpenAdapterFromLuid) -> i32;
        type QueryFn = unsafe extern "system" fn(*mut D3dkmtQueryAdapterInfo) -> i32;
        type CloseFn = unsafe extern "system" fn(*const D3dkmtCloseAdapter) -> i32;
        let open: OpenFn = unsafe { core::mem::transmute(open_p) };
        let query: QueryFn = unsafe { core::mem::transmute(query_p) };
        let close: CloseFn = unsafe { core::mem::transmute(close_p) };

        let mut args = D3dkmtOpenAdapterFromLuid {
            adapter_luid: luid,
            h_adapter: 0,
        };
        let status = unsafe { open(&mut args) };
        if status >= 0 {
            let mut filename = D3dkmtUmdFilenameInfo {
                version: KMTUMDVERSION_DX12,
                umd_file_name: [0; 260],
            };
            let mut info = D3dkmtQueryAdapterInfo {
                h_adapter: args.h_adapter,
                query_type: KMTQAITYPE_UMDRIVERNAME,
                private_driver_data: (&mut filename as *mut D3dkmtUmdFilenameInfo).cast(),
                private_driver_data_size: size_of::<D3dkmtUmdFilenameInfo>() as u32,
            };
            let qstatus = unsafe { query(&mut info) };
            let name = if qstatus >= 0 {
                utf16_nul_to_string(&filename.umd_file_name)
            } else {
                String::new()
            };
            println!("DX12_DISCOVERY status=0x{:08x} name={name}", qstatus as u32);
            let end = D3dkmtCloseAdapter {
                h_adapter: args.h_adapter,
            };
            unsafe { close(&end) };
        } else {
            println!("DX12_DISCOVERY adapter-open=0x{:08x}", status as u32);
        }
        unsafe { FreeLibrary(module) };
    }

    pub fn run() -> u8 {
        let dxgi = load_sys32("dxgi.dll");
        let d3d12 = load_sys32("d3d12.dll");
        let factory_p = if dxgi.is_null() {
            ptr::null()
        } else {
            unsafe { GetProcAddress(dxgi, b"CreateDXGIFactory1\0".as_ptr()) }
        };
        let device_p = if d3d12.is_null() {
            ptr::null()
        } else {
            unsafe { GetProcAddress(d3d12, b"D3D12CreateDevice\0".as_ptr()) }
        };
        if factory_p.is_null() || device_p.is_null() {
            println!("PUBLIC_RUNTIME missing system DXGI/D3D12 entry points");
            return 3;
        }
        type CreateFactoryFn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
        type CreateDeviceFn =
            unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;
        let create_factory: CreateFactoryFn = unsafe { core::mem::transmute(factory_p) };
        let create_device: CreateDeviceFn = unsafe { core::mem::transmute(device_p) };

        let mut factory = ptr::null_mut();
        if unsafe { create_factory(&IID_IDXGI_FACTORY1, &mut factory) } < 0 || factory.is_null() {
            println!("PUBLIC_RUNTIME DXGI factory creation failed");
            return 3;
        }

        // IDXGIFactory1::EnumAdapters1 is vtable slot 12.
        let factory_vtbl = unsafe { *(factory as *const *const *const c_void) };
        type EnumAdapters1Fn =
            unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        let enum_adapters1: EnumAdapters1Fn = unsafe { core::mem::transmute(*factory_vtbl.add(12)) };

        let mut found = 0u32;
        let mut created = 0u32;
        for index in 0u32.. {
            let mut adapter = ptr::null_mut();
            let st = unsafe { enum_adapters1(factory, index, &mut adapter) };
            if st == DXGI_ERROR_NOT_FOUND {
                break;
            }
            if st < 0 {
                println!("PUBLIC_RUNTIME adapter enumeration failed");
                break;
            }
            // IDXGIAdapter1::GetDesc1 is vtable slot 10.
            let adapter_vtbl = unsafe { *(adapter as *const *const *const c_void) };
            type GetDesc1Fn =
                unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32;
            let get_desc1: GetDesc1Fn = unsafe { core::mem::transmute(*adapter_vtbl.add(10)) };
            let mut desc: DxgiAdapterDesc1 = unsafe { core::mem::zeroed() };
            if unsafe { get_desc1(adapter, &mut desc) } >= 0 {
                let name = utf16_nul_to_string(&desc.description);
                if is_lightning_hardware_adapter(desc.vendor_id, desc.device_id, desc.flags, &name)
                {
                    println!(
                        "ADAPTER index={index} luid={:08x}:{:08x} vendor={:04x} device={:04x} name={name}",
                        desc.adapter_luid.high_part as u32,
                        desc.adapter_luid.low_part,
                        desc.vendor_id,
                        desc.device_id
                    );
                    found += 1;
                    report_umd(desc.adapter_luid);
                    let mut device = ptr::null_mut();
                    let dst = unsafe {
                        create_device(
                            adapter,
                            D3D_FEATURE_LEVEL_11_0,
                            &IID_ID3D12_DEVICE,
                            &mut device,
                        )
                    };
                    println!(
                        "D3D12CreateDevice feature=11_0 status=0x{:08x} device={}",
                        dst as u32,
                        if device.is_null() { "null" } else { "created" }
                    );
                    if dst >= 0 && !device.is_null() {
                        created += 1;
                        unsafe { com_release(device) };
                    }
                }
            }
            unsafe { com_release(adapter) };
        }
        unsafe {
            com_release(factory);
            FreeLibrary(d3d12);
            FreeLibrary(dxgi);
        }
        if found == 0 {
            println!("PUBLIC_RUNTIME no Lightning hardware adapter found");
        }
        if created > 0 {
            0
        } else if found > 0 {
            2
        } else {
            4
        }
    }
}

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        ExitCode::from(win::run())
    }
    #[cfg(not(windows))]
    {
        println!("PUBLIC_RUNTIME probe requires Windows DXGI/D3D12 runtime");
        ExitCode::from(4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_adapter_filter_rejects_software_warp_and_matches_pci_or_name() {
        assert!(is_lightning_hardware_adapter(0x1234, 0x11F1, 0, "Generic"));
        assert!(is_lightning_hardware_adapter(0x1002, 0x744C, 0, "Qemu Lightning Render"));
        assert!(!is_lightning_hardware_adapter(
            0x1234,
            0x11F1,
            DXGI_ADAPTER_FLAG_SOFTWARE,
            "Qemu Lightning Software"
        ));
        assert!(!is_lightning_hardware_adapter(0x1414, 0x008C, 0, "Microsoft Basic Render"));
    }

    #[test]
    fn utf16_nul_decoder_truncates_at_first_nul() {
        let wide = [b'Q' as u16, b'L' as u16, 0, b'X' as u16];
        assert_eq!(utf16_nul_to_string(&wide), "QL");
    }
}
