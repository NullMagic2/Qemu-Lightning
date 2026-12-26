//! Reusable CPU command tapes expanded into the existing native parent stream.
//! Input object lifetimes remain application-owned, as required by D3D12.
//! The parent captures consumed native owners and pins the bundle allocator.
use super::*;
pub(super) struct Tape{pub head:usize,pub tail:usize,pub targets:Option<[u32;11]>}
impl Tape{pub const EMPTY:Self=Self{head:0,tail:0,targets:None};}
struct Use{next:usize,allocator:AllocatorLease,runtime_list:u64}
pub(super) fn release(tape:Tape,mut uses:usize){
    let mut head=tape.head;
    while head!=0{let next=unsafe{*(head as *const usize)};unsafe{ql_dx12_native_recording_free(head as *mut core::ffi::c_void)};head=next;}
    while uses!=0{let pin=unsafe{(uses as *const Use).read()};unsafe{ql_dx12_native_recording_free(uses as *mut core::ffi::c_void)};uses=pin.next;native_objects::release_command_allocator(pin.allocator);}
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_list_size(device:usize,cookie:u64,allocator:usize,allocator_cookie:u64)->usize{
    match native_objects::retain_bundle_allocator(device,cookie,allocator,allocator_cookie){Ok(lease)=>{native_objects::release_command_allocator(lease);native_objects::STORAGE_BYTES},Err(_)=>0}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_bundle_list_create(device:usize,cookie:u64,storage:usize,allocator:usize,allocator_cookie:u64,output:*mut u64)->i32{
    unsafe{create_list(device,cookie,storage,allocator,allocator_cookie,Kind::Direct,DirectMode::Draw,true,output)}
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_append(storage:usize,cookie:u64,node:usize)->i32{
    if node==0{return INVALID;}
    with_registry(|r|{
        let index=r.list(storage,cookie).ok_or(INVALID)?;let l=&mut r.lists[index];
        if l.operating{return Err(BUSY);}
        if !l.bundle || l.phase!=Phase::Recording{return Err(INVALID);}
        unsafe{*(node as *mut usize)=0;if l.bundle_commands.tail!=0{*(l.bundle_commands.tail as *mut usize)=node;}}
        if l.bundle_commands.head==0{l.bundle_commands.head=node;}l.bundle_commands.tail=node;Ok(())
    }).map_or_else(|e|e,|_|0)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_pipeline(storage:usize,cookie:u64,pipeline:usize,pipeline_cookie:u64)->i32{
    let key=with_registry(|r|{let l=&r.lists[r.list(storage,cookie).ok_or(INVALID)?];if !l.bundle || l.phase!=Phase::Recording || l.operating{return Err(INVALID);}Ok((l.device,l.device_cookie))});
    let (device,device_cookie)=match key{Ok(v)=>v,Err(e)=>return e};
    match native_pipelines::pipeline_is_compute(device,device_cookie,pipeline,pipeline_cookie){Ok(true)=>return 0,Ok(false)=>{},Err(e)=>return e}
    let p=match native_pipelines::retain_graphics_pipeline(device,device_cookie,pipeline,pipeline_cookie){Ok(p)=>p,Err(e)=>return e};
    let mut targets=[0;11];targets[..8].copy_from_slice(&p.render_target_formats());targets[8]=p.render_target_count();targets[9]=p.depth_format();targets[10]=p.sample_count();native_pipelines::release_graphics_pipeline(p);
    with_registry(|r|{let l=&mut r.lists[r.list(storage,cookie).ok_or(INVALID)?];if !l.bundle || l.phase!=Phase::Recording || l.operating{return Err(INVALID);}if l.bundle_commands.targets.is_some_and(|old|old!=targets){return Err(INVALID);}l.bundle_commands.targets=Some(targets);Ok(())}).map_or_else(|e|e,|_|0)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_bundle_begin(parent:usize,parent_cookie:u64,bundle:usize,bundle_cookie:u64,output:*mut usize)->i32{
    if output.is_null(){return INVALID;}
    let prepared=with_registry(|r|{
        let pi=r.list(parent,parent_cookie).ok_or(INVALID)?;let bi=r.list(bundle,bundle_cookie).ok_or(INVALID)?;
        let p=&r.lists[pi];let b=&r.lists[bi];
        if pi==bi || p.bundle || p.kind!=Kind::Direct || p.phase!=Phase::Recording || p.bundle_replaying || !b.bundle || b.phase!=Phase::Closed || p.device!=b.device || p.device_cookie!=b.device_cookie{return Err(INVALID);}
        if p.operating || b.operating || b.bundle_readers==u32::MAX{return Err(BUSY);}
        let (allocator,allocator_cookie)=b.allocator.as_ref().ok_or(INVALID)?.identity();let key=(pi,bi,p.device,p.device_cookie,allocator,allocator_cookie,b.bundle_commands.head,b.runtime_list as u64);
        r.lists[bi].bundle_readers+=1;Ok(key)
    });
    let (pi,bi,device,device_cookie,allocator,allocator_cookie,head,runtime_list)=match prepared{Ok(v)=>v,Err(e)=>return e};
    let pin=native_objects::retain_bundle_allocator(device,device_cookie,allocator,allocator_cookie);
    let pin=match pin{Ok(v)=>v,Err(e)=>{with_registry(|r|r.lists[bi].bundle_readers-=1);return e;}};
    let node=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<Use>())} as *mut Use;
    if node.is_null(){native_objects::release_command_allocator(pin);with_registry(|r|r.lists[bi].bundle_readers-=1);return NO_MEMORY;}
    let previous=with_registry(|r|{
        let p=&mut r.lists[pi];unsafe{node.write(Use{next:p.bundle_uses,allocator:pin,runtime_list});}p.bundle_uses=node as usize;p.bundle_replaying=true;p.bundle_error=0;
        // PSO and topology are the two state categories that are not inherited.
        p.direct_topology=0;p.direct_flags&=!DIRECT_TOPOLOGY_SET;p.pipeline.take()
    });
    if let Some(p)=previous{p.release();}unsafe{output.write(head)};0
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_note_error(storage:usize,cookie:u64,status:i32){
    if status>=0{return;}
    with_registry(|r|{if let Some(i)=r.list(storage,cookie){let l=&mut r.lists[i];if l.bundle_replaying{if l.bundle_error==0{l.bundle_error=status;}l.phase=Phase::Invalid;}}});
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_replay_status(storage:usize,cookie:u64)->i32{
    with_registry(|r|{let l=&r.lists[r.list(storage,cookie).ok_or(INVALID)?];if l.bundle_error<0{return Err(l.bundle_error);}if !l.bundle_replaying || l.phase!=Phase::Recording{return Err(INVALID);}Ok(())}).map_or_else(|e|e,|_|0)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_bundle_end(parent:usize,parent_cookie:u64,bundle:usize,bundle_cookie:u64){
    with_registry(|r|{if let Some(i)=r.list(parent,parent_cookie){r.lists[i].bundle_replaying=false;}if let Some(i)=r.list(bundle,bundle_cookie){assert!(r.lists[i].bundle_readers!=0);r.lists[i].bundle_readers-=1;}});
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_bundle_match_heaps(parent:usize,cookie:u64,count:u32,keys:*const u64)->i32{
    if count>2 || (count!=0 && keys.is_null()){return INVALID;}
    let keys=if count==0{&[][..]}else{unsafe{core::slice::from_raw_parts(keys,count as usize*2)}};
    with_registry(|r|{let p=&r.lists[r.list(parent,cookie).ok_or(INVALID)?];if !p.bundle_replaying{return Err(INVALID);}
        if p.shader_heaps.iter().flatten().count()!=count as usize{return Err(INVALID);}
        for heap in p.shader_heaps.iter().flatten(){let identity=unsafe{heap.caller_identity_locked()};if !keys.chunks_exact(2).any(|key|identity==(key[0] as usize,key[1])){return Err(INVALID);}}
        Ok(())
    }).map_or_else(|e|e,|_|0)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_list_is_bundle(storage:usize)->u32{
    with_registry(|r|u32::from(r.lists.iter().any(|l|l.state==State::Live&&l.storage==storage&&l.bundle)))
}

// Caller holds the common policy lock while the active bundle use is pinned.
pub(super) fn marker_runtime(list:&List)->u64{
    if list.bundle_replaying{unsafe{(*(list.bundle_uses as *const Use)).runtime_list}}
    else{list.runtime_list as u64}
}
