//! Module: lightning.direct3d_bridge.legacy_d3d8_acceptance
//! Purpose: Pure-Rust replacement for `legacy_d3d8_acceptance.cpp` (32-bit x86 HAL D3D8 check).
//! Created: 2026-12-25
//! Architecture: Exercises DXGI adapter enumeration, `vulkan-1.dll`, `d3d8.dll` (`Direct3DCreate8`),
//! HAL device creation with `D3DCREATE_SOFTWARE_VERTEXPROCESSING`, fixed-function `DrawPrimitiveUP`
//! green triangle on red background, `CopyRects` + `LockRect` pixel readback, and `Present`.

use core::ffi::c_void;
use core::ptr;
use std::process::ExitCode;

use lightning_direct3d_bridge::{
    d3d_common::{
        adapter_get_desc1, create_dxgi_factory1, factory_enum_adapters1, load_proc,
        PfnDirect3DCreate8,
    },
    win_ffi::*,
};

#[repr(C)]
#[derive(Clone, Copy)]
struct D3d8Vertex {
    x: f32,
    y: f32,
    z: f32,
    rhw: f32,
    color: DWORD,
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wp: usize, lp: isize) -> isize {
    sys::DefWindowProcW(hwnd, msg, wp, lp)
}

fn run() -> u8 {
    let mut factory_status = E_FAIL;
    if let Ok(factory) = create_dxgi_factory1() {
        factory_status = S_OK;
        for index in 0u32.. {
            match factory_enum_adapters1(&factory, index) {
                Ok(adapter) => {
                    if let Ok(desc) = adapter_get_desc1(&adapter) {
                        println!(
                            "dxgi={index} vendor={:04x} device={:04x} name={}",
                            desc.VendorId,
                            desc.DeviceId,
                            from_wide_nul(&desc.Description)
                        );
                    }
                }
                Err(_) => break,
            }
        }
    }
    println!("dxgi_factory=0x{:08x}", factory_status as u32);

    let vk = unsafe { sys::LoadLibraryW(to_wide("vulkan-1.dll").as_ptr()) };
    println!("vulkan_dll={}", usize::from(!vk.is_null()));
    if !vk.is_null() {
        unsafe {
            sys::FreeLibrary(vk);
        }
    }

    let (_d3d8_mod, direct3d_create8): (HMODULE, PfnDirect3DCreate8) =
        match unsafe { load_proc("d3d8.dll", "Direct3DCreate8") } {
            Ok(v) => v,
            Err(hr) => {
                eprintln!("Direct3DCreate8 load failed: 0x{:08x}", hr as u32);
                return 1;
            }
        };
    let d3d_raw = unsafe { direct3d_create8(D3D_SDK_VERSION_8) };
    if d3d_raw.is_null() {
        eprintln!("Direct3DCreate8 returned null");
        return 1;
    }
    let d3d = unsafe { ComPtr::from_raw(d3d_raw) };

    let class_name = to_wide("QemuLightningD3D8");
    let title = to_wide("Qemu-Lightning D3D8");
    let hwnd = unsafe {
        let hinst = sys::GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: wnd_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        sys::RegisterClassW(&wc);
        sys::CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            256,
            256,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        eprintln!("CreateWindowExW failed");
        return 2;
    }

    let mut pp = D3DPRESENT_PARAMETERS8 {
        BackBufferWidth: 256,
        BackBufferHeight: 256,
        BackBufferFormat: D3DFMT_X8R8G8B8,
        BackBufferCount: 1,
        SwapEffect: D3DSWAPEFFECT_DISCARD,
        hDeviceWindow: hwnd,
        Windowed: 1,
        ..Default::default()
    };

    // IDirect3D8::CreateDevice is vtable slot 15.
    let mut dev_raw: *mut IDirect3DDevice8 = ptr::null_mut();
    let create_hr = unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            UINT,
            UINT,
            HWND,
            DWORD,
            *mut D3DPRESENT_PARAMETERS8,
            *mut *mut IDirect3DDevice8,
        ) -> HRESULT = com_vtbl_slot(d3d.as_ptr() as *mut c_void, 15);
        f(
            d3d.as_ptr() as *mut c_void,
            D3DADAPTER_DEFAULT,
            D3DDEVTYPE_HAL,
            hwnd,
            D3DCREATE_SOFTWARE_VERTEXPROCESSING,
            &mut pp,
            &mut dev_raw,
        )
    };
    println!("create=0x{:08x}", create_hr as u32);
    if failed(create_hr) || dev_raw.is_null() {
        unsafe { sys::DestroyWindow(hwnd) };
        return 2;
    }
    let dev = unsafe { ComPtr::from_raw(dev_raw) };

    let verts: [D3d8Vertex; 3] = [
        D3d8Vertex { x: 128.0, y: 32.0, z: 0.5, rhw: 1.0, color: 0xFF00_FF00 },
        D3d8Vertex { x: 224.0, y: 224.0, z: 0.5, rhw: 1.0, color: 0xFF00_FF00 },
        D3d8Vertex { x: 32.0, y: 224.0, z: 0.5, rhw: 1.0, color: 0xFF00_FF00 },
    ];

    // Verified IDirect3DDevice8 vtable slots (from d3d8.h):
    // 15: Present, 16: GetBackBuffer, 27: CreateImageSurface, 28: CopyRects,
    // 34: BeginScene, 35: EndScene, 36: Clear, 50: SetRenderState,
    // 72: DrawPrimitiveUP, 76: SetVertexShader.
    let (center, corner, present_hr) = unsafe {
        let p = dev.as_ptr() as *mut c_void;
        let set_rs: unsafe extern "system" fn(*mut c_void, DWORD, DWORD) -> HRESULT =
            com_vtbl_slot(p, 50);
        let clear: unsafe extern "system" fn(*mut c_void, DWORD, *const c_void, DWORD, DWORD, f32, DWORD) -> HRESULT =
            com_vtbl_slot(p, 36);
        let begin_scene: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(p, 34);
        let set_vs: unsafe extern "system" fn(*mut c_void, DWORD) -> HRESULT = com_vtbl_slot(p, 76);
        let draw_up: unsafe extern "system" fn(*mut c_void, UINT, UINT, *const c_void, UINT) -> HRESULT =
            com_vtbl_slot(p, 72);
        let end_scene: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(p, 35);
        let get_bb: unsafe extern "system" fn(*mut c_void, UINT, UINT, *mut *mut IDirect3DSurface8) -> HRESULT =
            com_vtbl_slot(p, 16);
        let create_img: unsafe extern "system" fn(*mut c_void, UINT, UINT, UINT, *mut *mut IDirect3DSurface8) -> HRESULT =
            com_vtbl_slot(p, 27);
        let copy_rects: unsafe extern "system" fn(*mut c_void, *mut IDirect3DSurface8, *const RECT, UINT, *mut IDirect3DSurface8, *const POINT) -> HRESULT =
            com_vtbl_slot(p, 28);
        let present: unsafe extern "system" fn(*mut c_void, *const RECT, *const RECT, HWND, *const c_void) -> HRESULT =
            com_vtbl_slot(p, 15);

        let _ = set_rs(p, D3DRS_CULLMODE, D3DCULL_NONE);
        let _ = set_rs(p, D3DRS_LIGHTING, 0);
        let _ = clear(p, 0, ptr::null(), D3DCLEAR_TARGET, 0xFFFF_0000, 1.0, 0);
        let _ = begin_scene(p);
        let _ = set_vs(p, D3DFVF_XYZRHW | D3DFVF_DIFFUSE);
        let _ = draw_up(
            p,
            D3DPT_TRIANGLELIST,
            1,
            verts.as_ptr() as *const c_void,
            core::mem::size_of::<D3d8Vertex>() as UINT,
        );
        let _ = end_scene(p);

        let mut bb_raw = ptr::null_mut();
        let mut read_raw = ptr::null_mut();
        let _ = get_bb(p, 0, D3DBACKBUFFER_TYPE_MONO, &mut bb_raw);
        let _ = create_img(p, 256, 256, D3DFMT_A8R8G8B8, &mut read_raw);
        let (mut c_px, mut bg_px) = (0u32, 0u32);
        if !bb_raw.is_null() && !read_raw.is_null() {
            let bb = ComPtr::from_raw(bb_raw);
            let read = ComPtr::from_raw(read_raw);
            let _ = copy_rects(p, bb.as_ptr(), ptr::null(), 0, read.as_ptr(), ptr::null());
            let lock_rect: unsafe extern "system" fn(*mut c_void, *mut D3DLOCKED_RECT, *const RECT, DWORD) -> HRESULT =
                com_vtbl_slot(read.as_ptr() as *mut c_void, 9);
            let unlock_rect: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                com_vtbl_slot(read.as_ptr() as *mut c_void, 10);
            let mut locked = D3DLOCKED_RECT::default();
            if succeeded(lock_rect(read.as_ptr() as *mut c_void, &mut locked, ptr::null(), 0))
                && !locked.pBits.is_null()
            {
                let base = locked.pBits as *const u8;
                let pitch = locked.Pitch as usize;
                c_px = *(base.add(128 * pitch + 128 * 4) as *const u32);
                bg_px = *(base.add(8 * pitch + 8 * 4) as *const u32);
                let _ = unlock_rect(read.as_ptr() as *mut c_void);
            }
        }
        let phr = present(p, ptr::null(), ptr::null(), ptr::null_mut(), ptr::null());
        (c_px, bg_px, phr)
    };

    unsafe {
        sys::DestroyWindow(hwnd);
    }
    println!(
        "present=0x{:08x} center=0x{center:08x} corner=0x{corner:08x}",
        present_hr as u32
    );
    let ok = succeeded(present_hr)
        && (center & 0x00FF_FFFF) == 0x0000_FF00
        && (corner & 0x00FF_FFFF) == 0x00FF_0000;
    if ok { 0 } else { 3 }
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
