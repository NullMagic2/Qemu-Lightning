//! Module: lightning.transfers.win32.com
//! Purpose: Generic Rust COM RAII guards, vtable helpers, WIC wrappers, and OLE drag interfaces.
//! Created: 2026-12-24
//! Architecture: Centralizes all COM reference counting, vtable layouts, CoInit/OleInit guards,
//! STGMEDIUM ownership, WIC imaging calls, and OLE DataObject/DropTarget/DropSource trampolines.

#![allow(dead_code)]

use super::{ffi, shell::HdropRef, GlobalBuffer, Hwnd};
use std::{
    cell::RefCell,
    ffi::c_void,
    io,
    marker::PhantomData,
    mem::ManuallyDrop,
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

pub use ffi::{Guid, Hr};

pub const DROPEFFECT_COPY: u32 = 1;
const CF_HDROP: u16 = 15;

const IID_IUNKNOWN: Guid = Guid::ole_iid(0);
const IID_ISTREAM: Guid = Guid::ole_iid(0x0000_000c);
const IID_ISEQUENTIALSTREAM: Guid = Guid::new(
    0x0c73_3a30,
    0x2a1c,
    0x11ce,
    [0xad, 0xe5, 0x00, 0xaa, 0x00, 0x44, 0x77, 0x3d],
);
const IID_IDATAOBJECT: Guid = Guid::ole_iid(0x10e);
const IID_IDROPSOURCE: Guid = Guid::ole_iid(0x121);
const IID_IDROPTARGET: Guid = Guid::ole_iid(0x122);
const IID_ISHELLFOLDER: Guid = Guid::ole_iid(0x0002_14e6);
const IID_ISHELLITEM: Guid = Guid::new(
    0x4382_6d1e,
    0xe718,
    0x42ee,
    [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
);
const CLSID_PROGRESS_DIALOG: Guid = Guid::new(
    0xf838_3852,
    0xfcd3,
    0x11d1,
    [0xa6, 0xb9, 0x00, 0x60, 0x97, 0xdf, 0x5b, 0xd4],
);
const IID_IOPERATIONS_PROGRESS_DIALOG: Guid = Guid::new(
    0x0c9f_b851,
    0xe5c9,
    0x43eb,
    [0xa3, 0x70, 0xf0, 0x67, 0x7b, 0x13, 0x87, 0x4c],
);
const IID_IDATAOBJECTASYNCCAPABILITY: Guid = Guid::new(
    0x3d8b_0590,
    0xf691,
    0x11d2,
    [0x8e, 0xa9, 0x00, 0x60, 0x97, 0xdf, 0x5b, 0xd4],
);

pub fn check_hr(hr: Hr) -> io::Result<()> {
    if hr < 0 {
        Err(io::Error::from_raw_os_error(hr))
    } else {
        Ok(())
    }
}

/// RAII guard for `CoInitializeEx` / `CoUninitialize`.
pub struct CoInitGuard {
    _not_send: PhantomData<*mut ()>,
}

impl CoInitGuard {
    pub fn init_multithreaded() -> io::Result<Self> {
        check_hr(unsafe { ffi::CoInitializeEx(ptr::null_mut(), 0) })?;
        Ok(Self {
            _not_send: PhantomData,
        })
    }
}

impl Drop for CoInitGuard {
    fn drop(&mut self) {
        unsafe {
            ffi::CoUninitialize();
        }
    }
}

/// RAII guard for `OleInitialize` / `OleUninitialize`.
pub struct OleInitGuard {
    _not_send: PhantomData<*mut ()>,
}

impl OleInitGuard {
    pub fn init() -> io::Result<Self> {
        check_hr(unsafe { ffi::OleInitialize(ptr::null_mut()) })?;
        Ok(Self {
            _not_send: PhantomData,
        })
    }
}

impl Drop for OleInitGuard {
    fn drop(&mut self) {
        unsafe {
            ffi::OleUninitialize();
        }
    }
}

/// RAII guard for a `CoTaskMem`-allocated NUL-terminated UTF-16 string (`CoTaskMemFree` on Drop).
pub struct CoTaskMemWide {
    raw: *mut u16,
}

impl CoTaskMemWide {
    pub(crate) fn from_raw(raw: *mut u16) -> Option<Self> {
        (!raw.is_null()).then_some(Self { raw })
    }

    pub fn to_wide_units(&self) -> Vec<u16> {
        unsafe {
            let mut end = self.raw;
            while *end != 0 {
                end = end.add(1);
            }
            std::slice::from_raw_parts(self.raw, end.offset_from(self.raw) as usize).to_vec()
        }
    }
}

impl Drop for CoTaskMemWide {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                ffi::CoTaskMemFree(self.raw.cast());
            }
        }
    }
}

// ============================================================================
// Generic COM vtable & reference-counted pointer helpers
// ============================================================================

#[repr(C)]
struct UnknownVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, ffi::OutHandle) -> Hr,
    add_ref: usize,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
}

/// RAII owner of any COM interface pointer (`IUnknown::Release` on Drop).
pub struct ComPtr {
    raw: ffi::Handle,
}

impl ComPtr {
    pub(crate) fn from_raw(raw: ffi::Handle) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::other("Missing COM interface"))
        } else {
            Ok(Self { raw })
        }
    }

    pub(crate) fn create(call: impl FnOnce(ffi::OutHandle) -> Hr) -> io::Result<Self> {
        let mut raw = ptr::null_mut();
        check_hr(call(&mut raw))?;
        Self::from_raw(raw)
    }

    pub(crate) fn query_interface(&self, iid: &Guid) -> io::Result<Self> {
        Self::create(|out| unsafe { (self.vtable::<UnknownVtable>().query)(self.raw, iid, out) })
    }

    pub(crate) fn as_raw(&self) -> ffi::Handle {
        self.raw
    }

    pub(crate) fn into_raw(self) -> ffi::Handle {
        let raw = self.raw;
        let _ = ManuallyDrop::new(self);
        raw
    }

    pub(crate) unsafe fn vtable<T>(&self) -> &T {
        &**self.raw.cast::<*const T>()
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            (self.vtable::<UnknownVtable>().release)(self.raw);
        }
    }
}

/// Standard leading header for Rust-implemented COM objects.
#[repr(C)]
pub struct ComHeader {
    vtable: *const c_void,
    refs: AtomicU32,
}

pub trait ComInterface {
    fn iid() -> &'static Guid;
}

unsafe extern "system" fn com_query<T: ComInterface>(
    this: ffi::Handle,
    id: *const Guid,
    out: *mut ffi::Handle,
) -> Hr {
    if out.is_null() || id.is_null() {
        return ffi::E_POINTER;
    }
    *out = ptr::null_mut();
    if *id != IID_IUNKNOWN && *id != *T::iid() {
        return ffi::E_NOINTERFACE;
    }
    *out = this;
    com_add_ref(this);
    ffi::S_OK
}

unsafe extern "system" fn com_add_ref(this: ffi::Handle) -> u32 {
    (*(this as *mut ComHeader))
        .refs
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn com_release<T>(this: ffi::Handle) -> u32 {
    let count = (*(this as *mut ComHeader))
        .refs
        .fetch_sub(1, Ordering::AcqRel)
        - 1;
    if count == 0 {
        drop(Box::from_raw(this as *mut T));
    }
    count
}

// ============================================================================
// RAII STGMEDIUM & OLE Drag-and-Drop safe trait adapters
// ============================================================================

/// RAII wrapper over Win32 `STGMEDIUM` (`ReleaseStgMedium` on Drop).
pub struct StgMedium {
    raw: ffi::StgMediumRaw,
}

impl StgMedium {
    pub fn hdrop(&self) -> Option<HdropRef<'_>> {
        if self.raw.kind != 1 {
            return None;
        }
        HdropRef::from_raw(self.raw.handle)
    }
}

impl Drop for StgMedium {
    fn drop(&mut self) {
        unsafe {
            ffi::ReleaseStgMedium(&mut self.raw);
        }
    }
}

#[repr(C)]
struct IDataObjectGetVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, *mut ffi::Handle) -> Hr,
    add: unsafe extern "system" fn(ffi::Handle) -> u32,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
    get: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc, *mut ffi::StgMediumRaw) -> Hr,
}

/// Borrowed reference to an incoming `IDataObject` COM interface.
pub struct DataObjectRef<'a> {
    raw: ffi::Handle,
    _borrow: PhantomData<&'a ()>,
}

impl<'a> DataObjectRef<'a> {
    pub fn from_com_ptr(ptr: &'a ComPtr) -> Self {
        Self {
            raw: ptr.as_raw(),
            _borrow: PhantomData,
        }
    }

    pub fn get_hdrop(&self) -> io::Result<StgMedium> {
        let format = ffi::FormatEtc {
            format: CF_HDROP,
            target: ptr::null_mut(),
            aspect: 1,
            index: -1,
            medium: 1,
        };
        let mut raw = ffi::StgMediumRaw {
            kind: 0,
            handle: ptr::null_mut(),
            owner: ptr::null_mut(),
        };
        let hr = unsafe {
            let table = &**(self.raw as *const *const IDataObjectGetVtable);
            (table.get)(self.raw, &format, &mut raw)
        };
        if hr < 0 {
            return Err(io::Error::other("Not a file drag"));
        }
        Ok(StgMedium { raw })
    }
}

/// Safe Rust trait for serving OLE `IDataObject` payloads (`CF_HDROP`, `Shell IDList Array`, etc.).
pub trait DataObjectProvider: 'static {
    fn supported_formats(&self) -> Vec<u16>;
    fn render_format(&self, format: u16) -> Option<Vec<u8>>;
}

#[repr(C)]
struct DataObjectBox {
    header: ComHeader,
    provider: Box<dyn DataObjectProvider>,
}

impl ComInterface for DataObjectBox {
    fn iid() -> &'static Guid {
        &IID_IDATAOBJECT
    }
}

#[repr(C)]
struct DataObjectVtable {
    base: IDataObjectGetVtable,
    here: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc, *mut ffi::StgMediumRaw) -> Hr,
    query_get: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc) -> Hr,
    canonical: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc, *mut ffi::FormatEtc) -> Hr,
    set: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc, *const ffi::StgMediumRaw, i32) -> Hr,
    enum_formats: unsafe extern "system" fn(ffi::Handle, u32, *mut ffi::Handle) -> Hr,
    advise: unsafe extern "system" fn(ffi::Handle, *const ffi::FormatEtc, u32, ffi::Handle, *mut u32) -> Hr,
    unadvise: unsafe extern "system" fn(ffi::Handle, u32) -> Hr,
    enum_advise: unsafe extern "system" fn(ffi::Handle, *mut ffi::Handle) -> Hr,
}

unsafe extern "system" fn data_query_get(this: ffi::Handle, format: *const ffi::FormatEtc) -> Hr {
    if format.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const DataObjectBox);
    let requested = (*format).format;
    let supported = requested != 0 && obj.provider.supported_formats().contains(&requested);
    if supported && (*format).medium & 1 != 0 && (*format).aspect == 1 {
        ffi::S_OK
    } else {
        ffi::DV_E_FORMATETC
    }
}

unsafe extern "system" fn data_get(
    this: ffi::Handle,
    format: *const ffi::FormatEtc,
    medium: *mut ffi::StgMediumRaw,
) -> Hr {
    let status = data_query_get(this, format);
    if status < 0 {
        return status;
    }
    if medium.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const DataObjectBox);
    let Some(bytes) = obj.provider.render_format((*format).format) else {
        return ffi::DV_E_FORMATETC;
    };
    let Ok(buffer) = GlobalBuffer::from_bytes_zeroinit(&bytes) else {
        return ffi::E_OUTOFMEMORY;
    };
    *medium = ffi::StgMediumRaw {
        kind: 1,
        handle: buffer.into_raw(),
        owner: ptr::null_mut(),
    };
    ffi::S_OK
}

unsafe extern "system" fn data_not_impl_here(
    _this: ffi::Handle,
    _format: *const ffi::FormatEtc,
    _medium: *mut ffi::StgMediumRaw,
) -> Hr {
    ffi::E_NOTIMPL
}

unsafe extern "system" fn data_canonical(
    _this: ffi::Handle,
    _in: *const ffi::FormatEtc,
    out: *mut ffi::FormatEtc,
) -> Hr {
    if !out.is_null() {
        (*out).target = ptr::null_mut();
    }
    ffi::DATA_S_SAMEFORMATETC
}

unsafe extern "system" fn data_not_impl_set(
    _this: ffi::Handle,
    _format: *const ffi::FormatEtc,
    _medium: *const ffi::StgMediumRaw,
    _release: i32,
) -> Hr {
    ffi::E_NOTIMPL
}

unsafe extern "system" fn data_enum_formats(
    this: ffi::Handle,
    direction: u32,
    out: *mut ffi::Handle,
) -> Hr {
    if direction != 1 {
        return ffi::E_NOTIMPL;
    }
    let obj = &*(this as *const DataObjectBox);
    let formats: Vec<ffi::FormatEtc> = obj
        .provider
        .supported_formats()
        .into_iter()
        .filter(|&fmt| fmt != 0)
        .map(|fmt| ffi::FormatEtc {
            format: fmt,
            target: ptr::null_mut(),
            aspect: 1,
            index: -1,
            medium: 1,
        })
        .collect();
    ffi::SHCreateStdEnumFmtEtc(formats.len() as u32, formats.as_ptr(), out)
}

unsafe extern "system" fn data_advise(
    _this: ffi::Handle,
    _format: *const ffi::FormatEtc,
    _flags: u32,
    _sink: ffi::Handle,
    _connection: *mut u32,
) -> Hr {
    ffi::OLE_E_ADVISENOTSUPPORTED
}

unsafe extern "system" fn data_unadvise(_this: ffi::Handle, _connection: u32) -> Hr {
    ffi::OLE_E_ADVISENOTSUPPORTED
}

unsafe extern "system" fn data_enum_advise(_this: ffi::Handle, _out: *mut ffi::Handle) -> Hr {
    ffi::OLE_E_ADVISENOTSUPPORTED
}

static DATA_OBJECT_VTABLE: DataObjectVtable = DataObjectVtable {
    base: IDataObjectGetVtable {
        query: com_query::<DataObjectBox>,
        add: com_add_ref,
        release: com_release::<DataObjectBox>,
        get: data_get,
    },
    here: data_not_impl_here,
    query_get: data_query_get,
    canonical: data_canonical,
    set: data_not_impl_set,
    enum_formats: data_enum_formats,
    advise: data_advise,
    unadvise: data_unadvise,
    enum_advise: data_enum_advise,
};

pub fn create_data_object<P: DataObjectProvider>(provider: P) -> ComPtr {
    let raw = Box::into_raw(Box::new(DataObjectBox {
        header: ComHeader {
            vtable: &DATA_OBJECT_VTABLE as *const _ as *const c_void,
            refs: AtomicU32::new(1),
        },
        provider: Box::new(provider),
    })) as ffi::Handle;
    ComPtr { raw }
}

/// Safe Rust trait for handling OLE `IDropTarget` events.
pub trait DropTargetHandler: 'static {
    fn on_enter(&self, data: &DataObjectRef<'_>) -> bool;
    fn is_accepted(&self) -> bool;
}

#[repr(C)]
struct DropTargetBox {
    header: ComHeader,
    handler: Box<dyn DropTargetHandler>,
}

impl ComInterface for DropTargetBox {
    fn iid() -> &'static Guid {
        &IID_IDROPTARGET
    }
}

#[repr(C)]
struct DropTargetVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, *mut ffi::Handle) -> Hr,
    add: unsafe extern "system" fn(ffi::Handle) -> u32,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
    enter: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32, ffi::Point, *mut u32) -> Hr,
    over: unsafe extern "system" fn(ffi::Handle, u32, ffi::Point, *mut u32) -> Hr,
    leave: unsafe extern "system" fn(ffi::Handle) -> Hr,
    drop: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32, ffi::Point, *mut u32) -> Hr,
}

unsafe extern "system" fn target_enter(
    this: ffi::Handle,
    object: ffi::Handle,
    _keys: u32,
    _point: ffi::Point,
    effect: *mut u32,
) -> Hr {
    if effect.is_null() || object.is_null() {
        return ffi::E_POINTER;
    }
    if *effect & DROPEFFECT_COPY == 0 {
        return ffi::S_OK;
    }
    *effect &= DROPEFFECT_COPY;
    let target = &*(this as *const DropTargetBox);
    let data = DataObjectRef {
        raw: object,
        _borrow: PhantomData,
    };
    if !target.handler.on_enter(&data) {
        *effect = 0;
    }
    ffi::S_OK
}

unsafe extern "system" fn target_over(
    this: ffi::Handle,
    _keys: u32,
    _point: ffi::Point,
    effect: *mut u32,
) -> Hr {
    if effect.is_null() {
        return ffi::E_POINTER;
    }
    let target = &*(this as *const DropTargetBox);
    *effect &= if target.handler.is_accepted() {
        DROPEFFECT_COPY
    } else {
        0
    };
    ffi::S_OK
}

unsafe extern "system" fn target_leave(_this: ffi::Handle) -> Hr {
    ffi::S_OK
}

unsafe extern "system" fn target_drop(
    this: ffi::Handle,
    _object: ffi::Handle,
    _keys: u32,
    _point: ffi::Point,
    effect: *mut u32,
) -> Hr {
    if effect.is_null() {
        return ffi::E_POINTER;
    }
    let target = &*(this as *const DropTargetBox);
    *effect &= if target.handler.is_accepted() {
        DROPEFFECT_COPY
    } else {
        0
    };
    ffi::S_OK
}

static DROP_TARGET_VTABLE: DropTargetVtable = DropTargetVtable {
    query: com_query::<DropTargetBox>,
    add: com_add_ref,
    release: com_release::<DropTargetBox>,
    enter: target_enter,
    over: target_over,
    leave: target_leave,
    drop: target_drop,
};

pub fn create_drop_target<H: DropTargetHandler>(handler: H) -> ComPtr {
    let raw = Box::into_raw(Box::new(DropTargetBox {
        header: ComHeader {
            vtable: &DROP_TARGET_VTABLE as *const _ as *const c_void,
            refs: AtomicU32::new(1),
        },
        handler: Box::new(handler),
    })) as ffi::Handle;
    ComPtr { raw }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DragAction {
    Continue,
    Drop,
    Cancel,
}

/// Safe Rust trait for handling OLE `IDropSource::QueryContinueDrag`.
pub trait DropSourceHandler: 'static {
    fn query_continue(&self, escape_pressed: bool, key_state: u32) -> DragAction;
}

#[repr(C)]
struct DropSourceBox {
    header: ComHeader,
    handler: Box<dyn DropSourceHandler>,
}

impl ComInterface for DropSourceBox {
    fn iid() -> &'static Guid {
        &IID_IDROPSOURCE
    }
}

#[repr(C)]
struct DropSourceVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, *mut ffi::Handle) -> Hr,
    add: unsafe extern "system" fn(ffi::Handle) -> u32,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
    continue_drag: unsafe extern "system" fn(ffi::Handle, i32, u32) -> Hr,
    feedback: unsafe extern "system" fn(ffi::Handle, u32) -> Hr,
}

unsafe extern "system" fn source_continue(this: ffi::Handle, escape: i32, keys: u32) -> Hr {
    let source = &*(this as *const DropSourceBox);
    match source.handler.query_continue(escape != 0, keys) {
        DragAction::Continue => ffi::S_OK,
        DragAction::Drop => ffi::DRAGDROP_S_DROP,
        DragAction::Cancel => ffi::DRAGDROP_S_CANCEL,
    }
}

unsafe extern "system" fn source_feedback(_this: ffi::Handle, _effect: u32) -> Hr {
    ffi::DRAGDROP_S_USEDEFAULTCURSORS
}

static DROP_SOURCE_VTABLE: DropSourceVtable = DropSourceVtable {
    query: com_query::<DropSourceBox>,
    add: com_add_ref,
    release: com_release::<DropSourceBox>,
    continue_drag: source_continue,
    feedback: source_feedback,
};

pub fn create_drop_source<H: DropSourceHandler>(handler: H) -> ComPtr {
    let raw = Box::into_raw(Box::new(DropSourceBox {
        header: ComHeader {
            vtable: &DROP_SOURCE_VTABLE as *const _ as *const c_void,
            refs: AtomicU32::new(1),
        },
        handler: Box::new(handler),
    })) as ffi::Handle;
    ComPtr { raw }
}

pub fn register_drag_drop(window: Hwnd, target: &ComPtr) -> io::Result<()> {
    check_hr(unsafe { ffi::RegisterDragDrop(window.as_raw(), target.as_raw()) })
}

pub fn revoke_drag_drop(window: Hwnd) {
    unsafe {
        ffi::RevokeDragDrop(window.as_raw());
    }
}

/// Run `DoDragDrop` and return `(status_hr, chosen_effect)`.
pub fn do_drag_drop(data: &ComPtr, source: &ComPtr, allowed_effects: u32) -> (Hr, u32) {
    let mut effect = 0u32;
    let status = unsafe {
        ffi::DoDragDrop(data.as_raw(), source.as_raw(), allowed_effects, &mut effect)
    };
    (status, effect)
}

pub fn is_drop_succeeded(status: Hr, effect: u32) -> bool {
    status == ffi::DRAGDROP_S_DROP && (effect & DROPEFFECT_COPY) != 0
}

pub fn ole_set_clipboard(data: &ComPtr) -> io::Result<()> {
    check_hr(unsafe { ffi::OleSetClipboard(data.as_raw()) })
}

pub fn ole_is_current_clipboard(data: &ComPtr) -> bool {
    unsafe { ffi::OleIsCurrentClipboard(data.as_raw()) == ffi::S_OK }
}

#[repr(C)]
struct IShellFolderVtable {
    base: UnknownVtable,
    before_create_view: [usize; 5],
    create_view_object:
        unsafe extern "system" fn(ffi::Handle, ffi::Handle, *const Guid, ffi::OutHandle) -> Hr,
}

/// Drop `data` directly onto the filesystem Desktop folder (`FOLDERID_Desktop`) via `SHBindToObject`
/// and `IShellFolder::CreateViewObject(IID_IDropTarget)`.
pub fn drop_on_desktop(
    folder_pidl: ffi::Handle,
    owner: Hwnd,
    data: &ComPtr,
    point: ffi::Point,
) -> io::Result<()> {
    let folder = ComPtr::create(|out| unsafe {
        ffi::SHBindToObject(
            ptr::null_mut(),
            folder_pidl,
            ptr::null_mut(),
            &IID_ISHELLFOLDER,
            out,
        )
    })?;
    let drop_target = ComPtr::create(|out| unsafe {
        (folder.vtable::<IShellFolderVtable>().create_view_object)(
            folder.as_raw(),
            owner.as_raw(),
            &IID_IDROPTARGET,
            out,
        )
    })?;
    let mut effect = DROPEFFECT_COPY;
    check_hr(unsafe {
        (drop_target.vtable::<DropTargetVtable>().enter)(
            drop_target.as_raw(),
            data.as_raw(),
            1, // MK_LBUTTON
            point,
            &mut effect,
        )
    })?;
    if (effect & DROPEFFECT_COPY) == 0 {
        unsafe {
            (drop_target.vtable::<DropTargetVtable>().leave)(drop_target.as_raw());
        }
        return Err(io::Error::other("Windows Desktop folder rejected virtual drop"));
    }
    effect = DROPEFFECT_COPY;
    let _ = unsafe {
        (drop_target.vtable::<DropTargetVtable>().over)(
            drop_target.as_raw(),
            1,
            point,
            &mut effect,
        )
    };
    effect = DROPEFFECT_COPY;
    check_hr(unsafe {
        (drop_target.vtable::<DropTargetVtable>().drop)(
            drop_target.as_raw(),
            data.as_raw(),
            1,
            point,
            &mut effect,
        )
    })
}

pub const PDOPS_RUNNING: u32 = 1;
pub const PDOPS_PAUSED: u32 = 2;
pub const PDOPS_CANCELLED: u32 = 3;

#[repr(C)]
struct IOperationsProgressDialogVtable {
    base: UnknownVtable,
    start_progress_dialog: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32) -> Hr,
    stop_progress_dialog: unsafe extern "system" fn(ffi::Handle) -> Hr,
    set_operation: unsafe extern "system" fn(ffi::Handle, u32) -> Hr,
    set_mode: unsafe extern "system" fn(ffi::Handle, u32) -> Hr,
    update_progress: unsafe extern "system" fn(ffi::Handle, u64, u64, u64, u64, u64, u64) -> Hr,
    update_locations:
        unsafe extern "system" fn(ffi::Handle, ffi::Handle, ffi::Handle, ffi::Handle) -> Hr,
    reset_timer: unsafe extern "system" fn(ffi::Handle) -> Hr,
    pause_timer: unsafe extern "system" fn(ffi::Handle) -> Hr,
    resume_timer: unsafe extern "system" fn(ffi::Handle) -> Hr,
    get_milliseconds: unsafe extern "system" fn(ffi::Handle, *mut u64, *mut u64) -> Hr,
    get_operation_status: unsafe extern "system" fn(ffi::Handle, *mut u32) -> Hr,
}

fn simple_shell_item(path: &std::path::Path) -> Option<ComPtr> {
    let wide = super::wide_os(path.as_os_str());
    let pidl = unsafe { ffi::SHSimpleIDListFromPath(wide.as_ptr()) };
    if pidl.is_null() {
        return None;
    }
    let item = ComPtr::create(|out| unsafe {
        ffi::SHCreateItemFromIDList(pidl, &IID_ISHELLITEM, out)
    })
    .ok();
    unsafe {
        ffi::ILFree(pidl);
    }
    item
}

/// Native Windows Explorer copy progress window (`CLSID_ProgressDialog` / `IOperationsProgressDialog`)
/// with real-time byte/speed graph updates, Pause/Resume, and Cancel support.
pub struct OperationsProgressDialog {
    inner: ComPtr,
}

impl OperationsProgressDialog {
    pub fn start_copy(show_destination: bool) -> io::Result<Self> {
        const CLSCTX_INPROC_SERVER: u32 = 1;
        const PROGDLG_AUTOTIME: u32 = 0x02;
        const OPPROGDLG_ENABLEPAUSE: u32 = 0x80;
        const OPPROGDLG_DONTDISPLAYSOURCEPATH: u32 = 0x200;
        const OPPROGDLG_DONTDISPLAYDESTPATH: u32 = 0x400;
        const SPACTION_COPYING: u32 = 2;
        const PDM_RUN: u32 = 1;

        let inner = ComPtr::create(|out| unsafe {
            ffi::CoCreateInstance(
                &CLSID_PROGRESS_DIALOG,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IOPERATIONS_PROGRESS_DIALOG,
                out,
            )
        })?;
        let mut flags = PROGDLG_AUTOTIME | OPPROGDLG_ENABLEPAUSE | OPPROGDLG_DONTDISPLAYSOURCEPATH;
        if !show_destination {
            flags |= OPPROGDLG_DONTDISPLAYDESTPATH;
        }
        // Own the modeless progress window by the active foreground window (Explorer) so
        // Windows positions and Z-orders it directly in front of Explorer instead of behind it.
        let owner = unsafe { ffi::GetForegroundWindow() };
        check_hr(unsafe {
            (inner
                .vtable::<IOperationsProgressDialogVtable>()
                .start_progress_dialog)(inner.as_raw(), owner, flags)
        })?;
        let _ = unsafe {
            (inner
                .vtable::<IOperationsProgressDialogVtable>()
                .set_operation)(inner.as_raw(), SPACTION_COPYING)
        };
        let _ = unsafe {
            (inner.vtable::<IOperationsProgressDialogVtable>().set_mode)(inner.as_raw(), PDM_RUN)
        };
        let _ = unsafe {
            (inner
                .vtable::<IOperationsProgressDialogVtable>()
                .reset_timer)(inner.as_raw())
        };
        Ok(Self { inner })
    }

    pub fn update(&self, bytes_done: u64, bytes_total: u64, items_done: u64, items_total: u64) {
        let total_b = bytes_total.max(bytes_done).max(1);
        let total_i = items_total.max(items_done).max(1);
        unsafe {
            let _ = (self
                .inner
                .vtable::<IOperationsProgressDialogVtable>()
                .update_progress)(
                self.inner.as_raw(),
                bytes_done,
                total_b,
                bytes_done,
                total_b,
                items_done,
                total_i,
            );
        }
    }

    pub fn set_locations(
        &self,
        target_dir: Option<&std::path::Path>,
        current_item: &std::path::Path,
    ) {
        let target = target_dir.and_then(simple_shell_item);
        let item = simple_shell_item(current_item);
        if target.is_none() && item.is_none() {
            return;
        }
        unsafe {
            let _ = (self
                .inner
                .vtable::<IOperationsProgressDialogVtable>()
                .update_locations)(
                self.inner.as_raw(),
                ptr::null_mut(),
                target.as_ref().map_or(ptr::null_mut(), ComPtr::as_raw),
                item.as_ref().map_or(ptr::null_mut(), ComPtr::as_raw),
            );
        }
    }

    pub fn status(&self) -> u32 {
        let mut status = PDOPS_RUNNING;
        let hr = unsafe {
            (self
                .inner
                .vtable::<IOperationsProgressDialogVtable>()
                .get_operation_status)(self.inner.as_raw(), &mut status)
        };
        if hr < 0 {
            PDOPS_RUNNING
        } else {
            status
        }
    }
}

impl Drop for OperationsProgressDialog {
    fn drop(&mut self) {
        unsafe {
            let _ = (self
                .inner
                .vtable::<IOperationsProgressDialogVtable>()
                .stop_progress_dialog)(self.inner.as_raw());
        }
    }
}

// ============================================================================
// Streaming COM IStream & Virtual IDataObject + IDataObjectAsyncCapability
// ============================================================================

/// Safe Rust trait backing a read-only Win32 COM `IStream` for on-demand host file streaming.
pub trait StreamReader: 'static {
    fn size(&self) -> u64;
    fn read_bytes(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn seek_to(&mut self, pos: u64) -> io::Result<u64>;
    fn position(&self) -> u64;
}

#[repr(C)]
struct StreamBox {
    header: ComHeader,
    reader: RefCell<Box<dyn StreamReader>>,
}

#[repr(C)]
struct IStreamVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, *mut ffi::Handle) -> Hr,
    add: unsafe extern "system" fn(ffi::Handle) -> u32,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
    read: unsafe extern "system" fn(ffi::Handle, *mut u8, u32, *mut u32) -> Hr,
    write: unsafe extern "system" fn(ffi::Handle, *const u8, u32, *mut u32) -> Hr,
    seek: unsafe extern "system" fn(ffi::Handle, i64, u32, *mut u64) -> Hr,
    set_size: unsafe extern "system" fn(ffi::Handle, u64) -> Hr,
    copy_to: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u64, *mut u64, *mut u64) -> Hr,
    commit: unsafe extern "system" fn(ffi::Handle, u32) -> Hr,
    revert: unsafe extern "system" fn(ffi::Handle) -> Hr,
    lock_region: unsafe extern "system" fn(ffi::Handle, u64, u64, u32) -> Hr,
    unlock_region: unsafe extern "system" fn(ffi::Handle, u64, u64, u32) -> Hr,
    stat: unsafe extern "system" fn(ffi::Handle, *mut ffi::StatStg, u32) -> Hr,
    clone_stream: unsafe extern "system" fn(ffi::Handle, *mut ffi::Handle) -> Hr,
}

unsafe extern "system" fn stream_query(
    this: ffi::Handle,
    id: *const Guid,
    out: *mut ffi::Handle,
) -> Hr {
    if out.is_null() || id.is_null() {
        return ffi::E_POINTER;
    }
    *out = ptr::null_mut();
    if *id != IID_IUNKNOWN && *id != IID_ISEQUENTIALSTREAM && *id != IID_ISTREAM {
        return ffi::E_NOINTERFACE;
    }
    *out = this;
    com_add_ref(this);
    ffi::S_OK
}

unsafe extern "system" fn stream_read(
    this: ffi::Handle,
    pv: *mut u8,
    cb: u32,
    pcb_read: *mut u32,
) -> Hr {
    if pv.is_null() && cb > 0 {
        return ffi::E_POINTER;
    }
    if !pcb_read.is_null() {
        *pcb_read = 0;
    }
    if cb == 0 {
        return ffi::S_OK;
    }
    let obj = &*(this as *const StreamBox);
    let mut reader = obj.reader.borrow_mut();
    let slice = std::slice::from_raw_parts_mut(pv, cb as usize);
    let mut total = 0usize;
    while total < slice.len() {
        match reader.read_bytes(&mut slice[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(err) if err.raw_os_error() == Some(ffi::HRESULT_ERROR_CANCELLED) => {
                return ffi::HRESULT_ERROR_CANCELLED;
            }
            Err(_) => return ffi::STG_E_READFAULT,
        }
    }
    if !pcb_read.is_null() {
        *pcb_read = total as u32;
    }
    if total < cb as usize {
        ffi::S_FALSE
    } else {
        ffi::S_OK
    }
}

unsafe extern "system" fn stream_write(
    _this: ffi::Handle,
    _pv: *const u8,
    _cb: u32,
    _written: *mut u32,
) -> Hr {
    ffi::STG_E_ACCESSDENIED
}

unsafe extern "system" fn stream_seek(
    this: ffi::Handle,
    offset: i64,
    origin: u32,
    new_pos: *mut u64,
) -> Hr {
    let obj = &*(this as *const StreamBox);
    let mut reader = obj.reader.borrow_mut();
    let base: i128 = match origin {
        ffi::STREAM_SEEK_SET => 0,
        ffi::STREAM_SEEK_CUR => i128::from(reader.position()),
        ffi::STREAM_SEEK_END => i128::from(reader.size()),
        _ => return ffi::STG_E_INVALIDFUNCTION,
    };
    let target = base + i128::from(offset);
    if target < 0 || target > i128::from(u64::MAX) {
        return ffi::STG_E_INVALIDFUNCTION;
    }
    match reader.seek_to(target as u64) {
        Ok(pos) => {
            if !new_pos.is_null() {
                *new_pos = pos;
            }
            ffi::S_OK
        }
        Err(_) => ffi::STG_E_READFAULT,
    }
}

unsafe extern "system" fn stream_set_size(_this: ffi::Handle, _size: u64) -> Hr {
    ffi::STG_E_ACCESSDENIED
}

unsafe extern "system" fn stream_copy_to(
    this: ffi::Handle,
    dest: ffi::Handle,
    cb: u64,
    pcb_read: *mut u64,
    pcb_written: *mut u64,
) -> Hr {
    if dest.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const StreamBox);
    let dest_vtable = &**(dest as *const *const IStreamVtable);
    let mut remaining = cb;
    let mut buf = vec![0u8; 256 * 1024];
    let mut total_read = 0u64;
    let mut total_written = 0u64;
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        // Release RefMut before invoking `dest_vtable.write`, because an outgoing STA COM call
        // can dispatch incoming re-entrant calls (e.g. `IStream::Stat`) on this same thread.
        let read_res = obj.reader.borrow_mut().read_bytes(&mut buf[..want]);
        let n = match read_res {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.raw_os_error() == Some(ffi::HRESULT_ERROR_CANCELLED) => {
                return ffi::HRESULT_ERROR_CANCELLED;
            }
            Err(_) => return ffi::STG_E_READFAULT,
        };
        total_read += n as u64;
        let mut written = 0u32;
        let hr = (dest_vtable.write)(dest, buf.as_ptr(), n as u32, &mut written);
        total_written += u64::from(written);
        if hr < 0 {
            if !pcb_read.is_null() {
                *pcb_read = total_read;
            }
            if !pcb_written.is_null() {
                *pcb_written = total_written;
            }
            return hr;
        }
        remaining -= n as u64;
    }
    if !pcb_read.is_null() {
        *pcb_read = total_read;
    }
    if !pcb_written.is_null() {
        *pcb_written = total_written;
    }
    ffi::S_OK
}

unsafe extern "system" fn stream_commit(_this: ffi::Handle, _flags: u32) -> Hr {
    ffi::S_OK
}

unsafe extern "system" fn stream_revert(_this: ffi::Handle) -> Hr {
    ffi::E_NOTIMPL
}

unsafe extern "system" fn stream_lock(_this: ffi::Handle, _off: u64, _cb: u64, _kind: u32) -> Hr {
    ffi::STG_E_INVALIDFUNCTION
}

unsafe extern "system" fn stream_stat(
    this: ffi::Handle,
    out: *mut ffi::StatStg,
    flags: u32,
) -> Hr {
    const STATFLAG_NONAME: u32 = 1;
    if out.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const StreamBox);
    let size = obj.reader.borrow().size();
    let name = if flags & STATFLAG_NONAME != 0 {
        ptr::null_mut()
    } else {
        let mem = ffi::CoTaskMemAlloc(2) as *mut u16;
        if mem.is_null() {
            return ffi::E_OUTOFMEMORY;
        }
        *mem = 0;
        mem
    };
    *out = ffi::StatStg {
        name,
        kind: ffi::STGTY_STREAM,
        _pad0: 0,
        size,
        mtime: [0, 0],
        ctime: [0, 0],
        atime: [0, 0],
        mode: 0, // STGM_READ
        locks_supported: 0,
        clsid: Guid::new(0, 0, 0, [0; 8]),
        state_bits: 0,
        reserved: 0,
    };
    ffi::S_OK
}

unsafe extern "system" fn stream_clone(_this: ffi::Handle, out: *mut ffi::Handle) -> Hr {
    if !out.is_null() {
        *out = ptr::null_mut();
    }
    ffi::E_NOTIMPL
}

static ISTREAM_VTABLE: IStreamVtable = IStreamVtable {
    query: stream_query,
    add: com_add_ref,
    release: com_release::<StreamBox>,
    read: stream_read,
    write: stream_write,
    seek: stream_seek,
    set_size: stream_set_size,
    copy_to: stream_copy_to,
    commit: stream_commit,
    revert: stream_revert,
    lock_region: stream_lock,
    unlock_region: stream_lock,
    stat: stream_stat,
    clone_stream: stream_clone,
};

pub fn create_istream<R: StreamReader>(reader: R) -> ComPtr {
    let raw = Box::into_raw(Box::new(StreamBox {
        header: ComHeader {
            vtable: &ISTREAM_VTABLE as *const _ as *const c_void,
            refs: AtomicU32::new(1),
        },
        reader: RefCell::new(Box::new(reader)),
    })) as ffi::Handle;
    ComPtr { raw }
}

/// Safe Rust provider for a virtual Shell `IDataObject` + `IDataObjectAsyncCapability`.
/// Serves `CFSTR_FILEDESCRIPTORW` (`HGLOBAL`), `CFSTR_FILECONTENTS` (`IStream`),
/// `Preferred DropEffect` (`HGLOBAL`), and any optional clipboard formats.
pub trait VirtualDataProvider: 'static {
    fn file_contents_format(&self) -> u16;
    fn entry_count(&self) -> usize;
    fn hglobal_formats(&self) -> Vec<u16>;
    fn render_hglobal(&self, format: u16) -> Option<Vec<u8>>;
    fn open_file_stream(&self, index: usize) -> Option<ComPtr>;
    fn on_start_operation(&self) {}
    fn on_end_operation(&self) {}
}

#[repr(C)]
struct AsyncCapVtable {
    query: unsafe extern "system" fn(ffi::Handle, *const Guid, *mut ffi::Handle) -> Hr,
    add: unsafe extern "system" fn(ffi::Handle) -> u32,
    release: unsafe extern "system" fn(ffi::Handle) -> u32,
    set_async_mode: unsafe extern "system" fn(ffi::Handle, i32) -> Hr,
    get_async_mode: unsafe extern "system" fn(ffi::Handle, *mut i32) -> Hr,
    start_operation: unsafe extern "system" fn(ffi::Handle, ffi::Handle) -> Hr,
    in_operation: unsafe extern "system" fn(ffi::Handle, *mut i32) -> Hr,
    end_operation: unsafe extern "system" fn(ffi::Handle, Hr, ffi::Handle, u32) -> Hr,
}

#[repr(C)]
struct VirtualDataBox {
    data_vtable: *const DataObjectVtable,
    async_vtable: *const AsyncCapVtable,
    refs: AtomicU32,
    async_mode: AtomicBool,
    in_operation: AtomicBool,
    provider: Box<dyn VirtualDataProvider>,
}

const ASYNC_VTABLE_OFFSET: usize = std::mem::size_of::<*const DataObjectVtable>();

unsafe fn vdata_from_async(this: ffi::Handle) -> *mut VirtualDataBox {
    (this as *mut u8).sub(ASYNC_VTABLE_OFFSET) as *mut VirtualDataBox
}

unsafe fn vdata_query_inner(
    obj: *mut VirtualDataBox,
    id: *const Guid,
    out: *mut ffi::Handle,
) -> Hr {
    if out.is_null() || id.is_null() {
        return ffi::E_POINTER;
    }
    *out = ptr::null_mut();
    if *id == IID_IUNKNOWN || *id == IID_IDATAOBJECT {
        *out = obj as ffi::Handle;
        (*obj).refs.fetch_add(1, Ordering::Relaxed);
        return ffi::S_OK;
    }
    if *id == IID_IDATAOBJECTASYNCCAPABILITY {
        *out = &mut (*obj).async_vtable as *mut _ as ffi::Handle;
        (*obj).refs.fetch_add(1, Ordering::Relaxed);
        return ffi::S_OK;
    }
    ffi::E_NOINTERFACE
}

unsafe fn vdata_add_inner(obj: *mut VirtualDataBox) -> u32 {
    (*obj).refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe fn vdata_release_inner(obj: *mut VirtualDataBox) -> u32 {
    let count = (*obj).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if count == 0 {
        drop(Box::from_raw(obj));
    }
    count
}

unsafe extern "system" fn vdata_query(
    this: ffi::Handle,
    id: *const Guid,
    out: *mut ffi::Handle,
) -> Hr {
    vdata_query_inner(this as *mut VirtualDataBox, id, out)
}

unsafe extern "system" fn vdata_add(this: ffi::Handle) -> u32 {
    vdata_add_inner(this as *mut VirtualDataBox)
}

unsafe extern "system" fn vdata_release(this: ffi::Handle) -> u32 {
    vdata_release_inner(this as *mut VirtualDataBox)
}

unsafe extern "system" fn vdata_query_get(this: ffi::Handle, format: *const ffi::FormatEtc) -> Hr {
    if format.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const VirtualDataBox);
    let fmt = *format;
    if fmt.aspect != 1 || fmt.format == 0 {
        return ffi::DV_E_FORMATETC;
    }
    let fc = obj.provider.file_contents_format();
    if fc != 0 && fmt.format == fc {
        if fmt.medium & ffi::TYMED_ISTREAM == 0 {
            return ffi::DV_E_FORMATETC;
        }
        if fmt.index != -1 && (fmt.index < 0 || (fmt.index as usize) >= obj.provider.entry_count()) {
            return ffi::DV_E_LINDEX;
        }
        return ffi::S_OK;
    }
    if fmt.medium & ffi::TYMED_HGLOBAL != 0 && obj.provider.hglobal_formats().contains(&fmt.format)
    {
        ffi::S_OK
    } else {
        ffi::DV_E_FORMATETC
    }
}

unsafe extern "system" fn vdata_get(
    this: ffi::Handle,
    format: *const ffi::FormatEtc,
    medium: *mut ffi::StgMediumRaw,
) -> Hr {
    let status = vdata_query_get(this, format);
    if status < 0 {
        return status;
    }
    if medium.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*(this as *const VirtualDataBox);
    let fmt = *format;
    let fc = obj.provider.file_contents_format();
    if fc != 0 && fmt.format == fc {
        let index = if fmt.index < 0 { 0 } else { fmt.index as usize };
        let Some(stream) = obj.provider.open_file_stream(index) else {
            return ffi::DV_E_LINDEX;
        };
        *medium = ffi::StgMediumRaw {
            kind: ffi::TYMED_ISTREAM,
            handle: stream.into_raw(),
            owner: ptr::null_mut(),
        };
        return ffi::S_OK;
    }
    let Some(bytes) = obj.provider.render_hglobal(fmt.format) else {
        return ffi::DV_E_FORMATETC;
    };
    let Ok(buffer) = GlobalBuffer::from_bytes_zeroinit(&bytes) else {
        return ffi::E_OUTOFMEMORY;
    };
    *medium = ffi::StgMediumRaw {
        kind: ffi::TYMED_HGLOBAL,
        handle: buffer.into_raw(),
        owner: ptr::null_mut(),
    };
    ffi::S_OK
}

unsafe extern "system" fn vdata_enum_formats(
    this: ffi::Handle,
    direction: u32,
    out: *mut ffi::Handle,
) -> Hr {
    if direction != 1 {
        return ffi::E_NOTIMPL;
    }
    let obj = &*(this as *const VirtualDataBox);
    let mut formats: Vec<ffi::FormatEtc> = obj
        .provider
        .hglobal_formats()
        .into_iter()
        .filter(|&fmt| fmt != 0)
        .map(|fmt| ffi::FormatEtc {
            format: fmt,
            target: ptr::null_mut(),
            aspect: 1,
            index: -1,
            medium: ffi::TYMED_HGLOBAL,
        })
        .collect();
    let fc = obj.provider.file_contents_format();
    if fc != 0 {
        formats.push(ffi::FormatEtc {
            format: fc,
            target: ptr::null_mut(),
            aspect: 1,
            index: -1,
            medium: ffi::TYMED_ISTREAM,
        });
        // `OleSetClipboard` caches `EnumFormatEtc` into `"Ole Private Data"`, and `ole32`'s
        // `CClipDataObject::QueryGetData` compares `lindex` by exact equality (`-1 != 0`).
        // Advertising direct indices as well ensures Explorer's `Ctrl+V` `CanPaste` check
        // succeeds for `lindex == 0` while `vdata_get` serves all `0..entry_count()`.
        let advertised = obj.provider.entry_count().min(64);
        for idx in 0..advertised {
            formats.push(ffi::FormatEtc {
                format: fc,
                target: ptr::null_mut(),
                aspect: 1,
                index: idx as i32,
                medium: ffi::TYMED_ISTREAM,
            });
        }
    }
    ffi::SHCreateStdEnumFmtEtc(formats.len() as u32, formats.as_ptr(), out)
}

static VIRTUAL_DATA_VTABLE: DataObjectVtable = DataObjectVtable {
    base: IDataObjectGetVtable {
        query: vdata_query,
        add: vdata_add,
        release: vdata_release,
        get: vdata_get,
    },
    here: data_not_impl_here,
    query_get: vdata_query_get,
    canonical: data_canonical,
    set: data_not_impl_set,
    enum_formats: vdata_enum_formats,
    advise: data_advise,
    unadvise: data_unadvise,
    enum_advise: data_enum_advise,
};

unsafe extern "system" fn vasync_query(
    this: ffi::Handle,
    id: *const Guid,
    out: *mut ffi::Handle,
) -> Hr {
    vdata_query_inner(vdata_from_async(this), id, out)
}

unsafe extern "system" fn vasync_add(this: ffi::Handle) -> u32 {
    vdata_add_inner(vdata_from_async(this))
}

unsafe extern "system" fn vasync_release(this: ffi::Handle) -> u32 {
    vdata_release_inner(vdata_from_async(this))
}

unsafe extern "system" fn vasync_set_mode(this: ffi::Handle, is_async: i32) -> Hr {
    let obj = &*vdata_from_async(this);
    obj.async_mode.store(is_async != 0, Ordering::Release);
    ffi::S_OK
}

// Windows Shell's `IDataObjectAsyncCapability` (`IAsyncOperation`) specifies `VARIANT_TRUE`
// (`-1`) rather than Win32 `TRUE` (`1`) for `GetAsyncMode` and `InOperation`; returning `1`
// causes `shell32` (`if (fIsOpAsync == VARIANT_TRUE)`) to fall back to synchronous UI-thread copy.
const VARIANT_TRUE_BOOL: i32 = -1;

unsafe extern "system" fn vasync_get_mode(this: ffi::Handle, out: *mut i32) -> Hr {
    if out.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*vdata_from_async(this);
    *out = if obj.async_mode.load(Ordering::Acquire) {
        VARIANT_TRUE_BOOL
    } else {
        0
    };
    ffi::S_OK
}

unsafe extern "system" fn vasync_start(this: ffi::Handle, _reserved: ffi::Handle) -> Hr {
    let obj = &*vdata_from_async(this);
    obj.in_operation.store(true, Ordering::Release);
    obj.provider.on_start_operation();
    ffi::S_OK
}

unsafe extern "system" fn vasync_in_op(this: ffi::Handle, out: *mut i32) -> Hr {
    if out.is_null() {
        return ffi::E_POINTER;
    }
    let obj = &*vdata_from_async(this);
    *out = if obj.in_operation.load(Ordering::Acquire) {
        VARIANT_TRUE_BOOL
    } else {
        0
    };
    ffi::S_OK
}

unsafe extern "system" fn vasync_end(
    this: ffi::Handle,
    _result: Hr,
    _reserved: ffi::Handle,
    _effects: u32,
) -> Hr {
    let obj = &*vdata_from_async(this);
    obj.in_operation.store(false, Ordering::Release);
    obj.provider.on_end_operation();
    ffi::S_OK
}

static ASYNC_CAP_VTABLE: AsyncCapVtable = AsyncCapVtable {
    query: vasync_query,
    add: vasync_add,
    release: vasync_release,
    set_async_mode: vasync_set_mode,
    get_async_mode: vasync_get_mode,
    start_operation: vasync_start,
    in_operation: vasync_in_op,
    end_operation: vasync_end,
};

pub fn create_virtual_data_object<P: VirtualDataProvider>(provider: P) -> ComPtr {
    let raw = Box::into_raw(Box::new(VirtualDataBox {
        data_vtable: &VIRTUAL_DATA_VTABLE,
        async_vtable: &ASYNC_CAP_VTABLE,
        refs: AtomicU32::new(1),
        async_mode: AtomicBool::new(true),
        in_operation: AtomicBool::new(false),
        provider: Box::new(provider),
    })) as ffi::Handle;
    ComPtr { raw }
}

// ============================================================================
// Safe Windows Imaging Component (WIC) COM wrappers
// ============================================================================

pub mod wic {
    use super::{check_hr, ffi, ComPtr, Guid, Hr};
    use std::{io, ptr};

    const CLSID_WICIMAGING_FACTORY: Guid = Guid::new(
        0xcaca_f262,
        0x9370,
        0x4615,
        [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
    );
    const IID_IWICIMAGING_FACTORY: Guid = Guid::new(
        0xec5e_c8a9,
        0xc395,
        0x4314,
        [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
    );
    const GUID_WICPIXEL_FORMAT32BPP_BGRA: Guid = Guid::new(
        0x6fdd_c324,
        0x4e03,
        0x4bfe,
        [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f],
    );
    const GUID_WICPIXEL_FORMAT32BPP_RGBA: Guid = Guid::new(
        0xf5c7_ad2d,
        0x6a8d,
        0x43dd,
        [0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a, 0xe9],
    );
    const GUID_CONTAINER_FORMAT_PNG: Guid = Guid::new(
        0x1b7c_faf4,
        0x713f,
        0x473c,
        [0xbb, 0xcd, 0x61, 0x37, 0x42, 0x5f, 0xae, 0xaf],
    );

    // Omitted vtable slots follow the Windows SDK wincodec.h declaration order.
    #[repr(C)]
    struct FactoryVtable {
        base: super::UnknownVtable,
        from_name: usize,
        decoder: unsafe extern "system" fn(
            ffi::Handle,
            ffi::Handle,
            *const Guid,
            u32,
            ffi::OutHandle,
        ) -> Hr,
        from_file_info_decoder: [usize; 3],
        encoder: unsafe extern "system" fn(
            ffi::Handle,
            *const Guid,
            *const Guid,
            ffi::OutHandle,
        ) -> Hr,
        palette_converter_scaler_clipper: [usize; 4],
        flip_rotator: unsafe extern "system" fn(ffi::Handle, ffi::OutHandle) -> Hr,
    }

    #[repr(C)]
    struct DecoderVtable {
        base: super::UnknownVtable,
        methods_before_get_frame: [usize; 10],
        frame: unsafe extern "system" fn(ffi::Handle, u32, ffi::OutHandle) -> Hr,
    }

    #[repr(C)]
    struct SourceVtable {
        base: super::UnknownVtable,
        size: unsafe extern "system" fn(ffi::Handle, *mut u32, *mut u32) -> Hr,
        format_resolution_palette: [usize; 3],
        pixels: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32, u32, *mut u8) -> Hr,
    }

    #[repr(C)]
    struct RotatorVtable {
        source: SourceVtable,
        initialize: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32) -> Hr,
    }

    #[repr(C)]
    struct EncoderVtable {
        base: super::UnknownVtable,
        init: unsafe extern "system" fn(ffi::Handle, ffi::Handle, u32) -> Hr,
        methods_before_new_frame: [usize; 6],
        new_frame: unsafe extern "system" fn(ffi::Handle, ffi::OutHandle, ffi::OutHandle) -> Hr,
        commit: unsafe extern "system" fn(ffi::Handle) -> Hr,
    }

    #[repr(C)]
    struct FrameVtable {
        base: super::UnknownVtable,
        init: unsafe extern "system" fn(ffi::Handle, ffi::Handle) -> Hr,
        size: unsafe extern "system" fn(ffi::Handle, u32, u32) -> Hr,
        set_resolution: usize,
        format: unsafe extern "system" fn(ffi::Handle, *mut Guid) -> Hr,
        contexts_palette_thumbnail: [usize; 3],
        pixels: unsafe extern "system" fn(ffi::Handle, u32, u32, u32, *mut u8) -> Hr,
        write_source: usize,
        commit: unsafe extern "system" fn(ffi::Handle) -> Hr,
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    pub enum PixelOrder {
        Bgra,
        Rgba,
        Unsupported,
    }

    pub struct Factory(ComPtr);
    pub struct MemStream(ComPtr);
    pub struct Decoder(ComPtr);
    pub struct BitmapSource(ComPtr);
    pub struct PngEncoder(ComPtr);
    pub struct PngFrame(ComPtr);

    impl Factory {
        pub fn new() -> io::Result<Self> {
            ComPtr::create(|out| unsafe {
                ffi::CoCreateInstance(
                    &CLSID_WICIMAGING_FACTORY,
                    ptr::null_mut(),
                    1,
                    &IID_IWICIMAGING_FACTORY,
                    out,
                )
            })
            .map(Self)
        }

        pub fn create_decoder(&self, stream: &MemStream) -> io::Result<Decoder> {
            ComPtr::create(|out| unsafe {
                (self.0.vtable::<FactoryVtable>().decoder)(
                    self.0.as_raw(),
                    stream.0.as_raw(),
                    ptr::null(),
                    0,
                    out,
                )
            })
            .map(Decoder)
        }

        pub fn create_rotator(&self, source: &BitmapSource, transform: u32) -> io::Result<BitmapSource> {
            let rotator = ComPtr::create(|out| unsafe {
                (self.0.vtable::<FactoryVtable>().flip_rotator)(self.0.as_raw(), out)
            })?;
            check_hr(unsafe {
                (rotator.vtable::<RotatorVtable>().initialize)(
                    rotator.as_raw(),
                    source.0.as_raw(),
                    transform,
                )
            })?;
            Ok(BitmapSource(rotator))
        }

        pub fn create_png_encoder(&self, stream: &MemStream) -> io::Result<PngEncoder> {
            let encoder = ComPtr::create(|out| unsafe {
                (self.0.vtable::<FactoryVtable>().encoder)(
                    self.0.as_raw(),
                    &GUID_CONTAINER_FORMAT_PNG,
                    ptr::null(),
                    out,
                )
            })?;
            check_hr(unsafe {
                (encoder.vtable::<EncoderVtable>().init)(encoder.as_raw(), stream.0.as_raw(), 2)
            })?;
            Ok(PngEncoder(encoder))
        }
    }

    impl MemStream {
        pub fn new_empty() -> io::Result<Self> {
            ComPtr::from_raw(unsafe { ffi::SHCreateMemStream(ptr::null(), 0) }).map(Self)
        }

        pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
            let len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
            ComPtr::from_raw(unsafe { ffi::SHCreateMemStream(bytes.as_ptr(), len) }).map(Self)
        }

        pub fn read_all(&self, max_bytes: u64) -> io::Result<Vec<u8>> {
            let mut size = 0u64;
            check_hr(unsafe { ffi::IStream_Size(self.0.as_raw(), &mut size) })?;
            if size > max_bytes {
                return Err(io::Error::other("Encoded clipboard PNG is too large"));
            }
            let mut output = vec![0u8; size as usize];
            check_hr(unsafe { ffi::IStream_Reset(self.0.as_raw()) })?;
            check_hr(unsafe {
                ffi::IStream_Read(self.0.as_raw(), output.as_mut_ptr(), size as u32)
            })?;
            Ok(output)
        }
    }

    impl Decoder {
        pub fn frame(&self, index: u32) -> io::Result<BitmapSource> {
            ComPtr::create(|out| unsafe {
                (self.0.vtable::<DecoderVtable>().frame)(self.0.as_raw(), index, out)
            })
            .map(BitmapSource)
        }
    }

    impl BitmapSource {
        pub fn size(&self) -> io::Result<(u32, u32)> {
            let (mut width, mut height) = (0u32, 0u32);
            check_hr(unsafe {
                (self.0.vtable::<SourceVtable>().size)(self.0.as_raw(), &mut width, &mut height)
            })?;
            Ok((width, height))
        }

        pub fn convert_to_bgra32(&self) -> io::Result<BitmapSource> {
            ComPtr::create(|out| unsafe {
                ffi::WICConvertBitmapSource(&GUID_WICPIXEL_FORMAT32BPP_BGRA, self.0.as_raw(), out)
            })
            .map(BitmapSource)
        }

        pub fn copy_pixels(&self, stride: u32, buffer: &mut [u8]) -> io::Result<()> {
            check_hr(unsafe {
                (self.0.vtable::<SourceVtable>().pixels)(
                    self.0.as_raw(),
                    ptr::null_mut(),
                    stride,
                    buffer.len() as u32,
                    buffer.as_mut_ptr(),
                )
            })
        }
    }

    impl PngEncoder {
        pub fn create_frame(&self) -> io::Result<PngFrame> {
            let frame = ComPtr::create(|out| unsafe {
                (self.0.vtable::<EncoderVtable>().new_frame)(self.0.as_raw(), out, ptr::null_mut())
            })?;
            check_hr(unsafe { (frame.vtable::<FrameVtable>().init)(frame.as_raw(), ptr::null_mut()) })?;
            Ok(PngFrame(frame))
        }

        pub fn commit(&self) -> io::Result<()> {
            check_hr(unsafe { (self.0.vtable::<EncoderVtable>().commit)(self.0.as_raw()) })
        }
    }

    impl PngFrame {
        pub fn set_size(&self, width: u32, height: u32) -> io::Result<()> {
            check_hr(unsafe { (self.0.vtable::<FrameVtable>().size)(self.0.as_raw(), width, height) })
        }

        pub fn negotiate_bgra_or_rgba(&self) -> io::Result<PixelOrder> {
            let mut fmt = GUID_WICPIXEL_FORMAT32BPP_BGRA;
            check_hr(unsafe { (self.0.vtable::<FrameVtable>().format)(self.0.as_raw(), &mut fmt) })?;
            if fmt == GUID_WICPIXEL_FORMAT32BPP_BGRA {
                Ok(PixelOrder::Bgra)
            } else if fmt == GUID_WICPIXEL_FORMAT32BPP_RGBA {
                Ok(PixelOrder::Rgba)
            } else {
                Ok(PixelOrder::Unsupported)
            }
        }

        pub fn write_pixels(&self, height: u32, stride: u32, pixels: &mut [u8]) -> io::Result<()> {
            check_hr(unsafe {
                (self.0.vtable::<FrameVtable>().pixels)(
                    self.0.as_raw(),
                    height,
                    stride,
                    pixels.len() as u32,
                    pixels.as_mut_ptr(),
                )
            })
        }

        pub fn commit(&self) -> io::Result<()> {
            check_hr(unsafe { (self.0.vtable::<FrameVtable>().commit)(self.0.as_raw()) })
        }
    }
}
