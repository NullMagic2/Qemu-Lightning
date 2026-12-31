//! Production HostService exercised through explicit renderer ABI models.
//! No GPU,driver or Windows runtime is initialized by this fixture.
use lightning_guest_vulkan::{transport_contract::SyncPoint, HostOptions, HostService};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering},
};
static OBSERVER:AtomicPtr<c_void>=AtomicPtr::new(std::ptr::null_mut());
static CONTEXT:AtomicU32=AtomicU32::new(0);
static FENCE:AtomicU64=AtomicU64::new(0);
static RING:AtomicU32=AtomicU32::new(0);
static SUBMITS:AtomicU32=AtomicU32::new(0);
static DESTROYS:AtomicU32=AtomicU32::new(0);
static FAIL_SUBMIT:AtomicBool=AtomicBool::new(false);
static FAIL_FENCE:AtomicBool=AtomicBool::new(false);
unsafe extern "C" {fn qlv_observe_fence(cookie:*mut c_void,context:u32,ring:u32,fence:u64);}
#[no_mangle] extern "C" fn qlv_venus_initialize(cookie:*mut c_void)->i32{assert!(!cookie.is_null());OBSERVER.store(cookie,Ordering::SeqCst);0}
#[no_mangle] extern "C" fn qlv_venus_cleanup(cookie:*mut c_void){assert_eq!(OBSERVER.swap(std::ptr::null_mut(),Ordering::SeqCst),cookie);}
#[no_mangle] extern "C" fn qlv_venus_context_create(context:u32,name:*const u8,bytes:u32)->i32{assert!(!name.is_null() && bytes>0);CONTEXT.store(context,Ordering::SeqCst);0}
#[no_mangle] extern "C" fn qlv_venus_context_destroy(context:u32){assert_eq!(context,CONTEXT.load(Ordering::SeqCst));DESTROYS.fetch_add(1,Ordering::SeqCst);}
#[no_mangle] extern "C" fn qlv_venus_submit(context:u32,commands:*mut c_void,words:u32)->i32{assert_eq!(context,CONTEXT.load(Ordering::SeqCst));assert!(!commands.is_null() && words==1);SUBMITS.fetch_add(1,Ordering::SeqCst);if FAIL_SUBMIT.load(Ordering::SeqCst){-1}else{0}}
#[no_mangle] extern "C" fn qlv_venus_fence(context:u32,ring:u32,fence:u64)->i32{assert_eq!(context,CONTEXT.load(Ordering::SeqCst));RING.store(ring,Ordering::SeqCst);FENCE.store(fence,Ordering::SeqCst);if FAIL_FENCE.load(Ordering::SeqCst){-1}else{0}}
// Close contains a blob-release path even when this fixture creates no blobs.
#[no_mangle] extern "C" fn qlv_venus_blob_detach(_:u32,_:u32){panic!("unexpected blob detach")}
#[no_mangle] extern "C" fn qlv_venus_blob_destroy(_:u32){panic!("unexpected blob destroy")}
fn run_retirement_check() {
 let mut service=HostService::open(1,HostOptions::default()).unwrap();
 let context=service.create_context().unwrap();
 let (sync,_)=service.create_sync(context,0,true).unwrap();
 let (removed,_)=service.create_sync(context,0,true).unwrap();
 // Neither command-only batches nor a no-op create an observable signal.
 for _ in 0..32 {
     service.submit(context,7,&[0,0,0,0],&[]).unwrap();
 }
 service.submit(context,7,&[],&[]).unwrap();
 assert_eq!(SUBMITS.swap(0,Ordering::SeqCst),32);
 assert_eq!(FENCE.load(Ordering::SeqCst),0);
 assert!(service.submit(context,7,&[0,0,0,0],&[SyncPoint{sync:0,value:1}]).is_err());
 assert_eq!(SUBMITS.load(Ordering::SeqCst),0);
 let points=[SyncPoint{sync,value:17},SyncPoint{sync:removed,value:19}];
 service.submit(context,7,&[0,0,0,0],&points).unwrap();
 assert_eq!(FENCE.load(Ordering::SeqCst),1);
 assert_eq!(service.read_sync(context,sync).unwrap(),0);
 FAIL_SUBMIT.store(true,Ordering::SeqCst);
 assert!(service.submit(context,7,&[0,0,0,0],&[]).is_err());
 assert_eq!(SUBMITS.load(Ordering::SeqCst),2);
 // Confirmed host context loss must not turn an unretired GPU fence into success.
 assert_eq!(service.read_sync(context,sync).unwrap(),0);
 assert_eq!(service.read_sync(context,sync).unwrap(),0);
 assert!(service.create_sync(context,99,false).is_err());
 assert!(service.write_sync(context,sync,99).is_err());
 assert!(service.submit(context,7,&[0,0,0,0],&[]).is_err());
 assert_eq!(SUBMITS.load(Ordering::SeqCst),2);
 // A lost decoder must accept only a real retirement fence,with no command
 // replay and no counter advancement until its actual observer callback.
 let terminal=[SyncPoint{sync,value:23}];
 FAIL_FENCE.store(true,Ordering::SeqCst);
 assert!(service.submit(context,7,&[],&terminal).is_err());
 assert_eq!(service.read_sync(context,sync).unwrap(),0);
 FAIL_FENCE.store(false,Ordering::SeqCst);
 service.submit(context,7,&[],&terminal).unwrap();
 assert_eq!(SUBMITS.load(Ordering::SeqCst),2);
 assert_eq!(service.read_sync(context,sync).unwrap(),0);
 assert!(service.submit(context,7,&[0,0,0,0],&[]).is_err());
 assert!(service.submit((2u64<<32)|(context&0xffff_ffff),7,&[],&terminal).is_err());
 // Independent pending references survive removal of a public sync handle.
 service.destroy_sync(context,removed).unwrap();
 assert!(service.read_sync(context,removed).is_err());
 unsafe{qlv_observe_fence(OBSERVER.load(Ordering::SeqCst),CONTEXT.load(Ordering::SeqCst),RING.load(Ordering::SeqCst),FENCE.load(Ordering::SeqCst));}
 assert_eq!(service.read_sync(context,sync).unwrap(),23);
 service.destroy_sync(context,sync).unwrap();
 assert!(service.read_sync(context,sync).is_err());
 assert!(service.read_sync((2u64<<32)|(context & 0xffff_ffff),sync).is_err());
 service.close_context(context).unwrap();
 assert!(service.read_sync(context,sync).is_err());
 assert_eq!(DESTROYS.load(Ordering::SeqCst),1);drop(service);
 assert!(OBSERVER.load(Ordering::SeqCst).is_null());
 println!("PASS production host lost-context retirement:actual observer callback gates sync values;no fabricated completion;read/destroy survive loss;writes,new syncs and command streams remain refused;real retirement fences survive loss without replay;pending Arc owners survive handle retirement;stale/closed context checks preserved. Renderer ABI model;no physical GPU qualification.");
}

fn main() {
    run_retirement_check();
}

#[cfg(test)]
mod tests {
    #[test]
    fn lost_context_retirement_abi_passes() {
        super::run_retirement_check();
    }
}
