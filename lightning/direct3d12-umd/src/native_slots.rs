//! Fallible storage for native registries whose leases retain indices and cookies.
use core::{alloc::Layout,ops::{Deref,DerefMut},ptr::NonNull};
const NO_MEMORY:i32=0x8007_000Eu32 as i32;
unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
    fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
}
pub struct Slots<T>{data:NonNull<T>,len:usize}
impl<T> Slots<T>{
    pub const fn new()->Self{Self{data:NonNull::dangling(),len:0}}
    pub fn reserve(&mut self,vacant:impl Fn(&T)->bool,empty:impl Fn()->T)->Result<usize,i32>{
        if let Some(index)=self.iter().position(vacant){return Ok(index);}
        let len=if self.len==0{8}else{self.len.checked_mul(2).ok_or(NO_MEMORY)?};
        let layout=Layout::array::<T>(len).map_err(|_|NO_MEMORY)?;
        if layout.align()>2*core::mem::size_of::<usize>() || layout.size()==0{return Err(NO_MEMORY);}
        let data=NonNull::new(unsafe{ql_dx12_native_recording_allocate(layout.size())}.cast::<T>()).ok_or(NO_MEMORY)?;
        for index in self.len..len{unsafe{data.as_ptr().add(index).write(empty());}}
        let index=self.len;
        // Move initialized slots without running their native-owner cleanup.
        // Callers hold the registry lock; external leases store indices/cookies.
        if self.len!=0{unsafe{
            core::ptr::copy_nonoverlapping(self.data.as_ptr(),data.as_ptr(),self.len);
            ql_dx12_native_recording_free(self.data.as_ptr().cast());
        }}
        self.data=data;self.len=len;Ok(index)
    }
    pub fn release_empty(&mut self,vacant:impl Fn(&T)->bool){
        if self.len!=0 && self.iter().all(vacant){self.clear();}
    }
    fn clear(&mut self){
        if self.len!=0{unsafe{
            core::ptr::drop_in_place(core::ptr::slice_from_raw_parts_mut(self.data.as_ptr(),self.len));
            ql_dx12_native_recording_free(self.data.as_ptr().cast());
        }}
        self.data=NonNull::dangling();self.len=0;
    }
}
impl<T> Deref for Slots<T>{type Target=[T];fn deref(&self)->&[T]{unsafe{core::slice::from_raw_parts(self.data.as_ptr(),self.len)}}}
impl<T> DerefMut for Slots<T>{fn deref_mut(&mut self)->&mut [T]{unsafe{core::slice::from_raw_parts_mut(self.data.as_ptr(),self.len)}}}
impl<T> Drop for Slots<T>{fn drop(&mut self){self.clear();}}
