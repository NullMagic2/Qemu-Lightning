//! Sparse image tile facts live with the existing exact resource generation.
//! Each nonnull tile retains its physical heap; receipts,not API return,commit.
use super::*;
use crate::native_resources::{self,ImageHeapLease};
use crate::resources::SparseBinding;
pub use crate::native_resources::sparse_buffers::Update;
#[derive(Clone,Copy)]struct Tile{heap:Option<ImageHeapLease>,offset:u64}
impl Tile{const NULL:Self=Self{heap:None,offset:0};}
struct Mapping{current:usize,prospective:usize,count:usize,ready:bool,target:u64,uncertain:bool}
pub(super) struct Lease{index:usize,generation:u64,sequence:u64,heap:Option<ImageHeapLease>,source:Option<(usize,u64,u32,u32,u32)>,updates:usize,count:usize,cursor:usize,waiting:bool,accepted:bool,submitted:bool,validated:bool,bound:bool}
unsafe extern "C"{
 fn ql_dx12_native_sparse_image_create(adapter:usize,request:*const ImageRequest,mips:u32,output:*mut ImageResult,facts:*mut u64)->i32;
 fn ql_dx12_native_sparse_image_validate(adapter:usize,token:u64,count:u32,records:*const SparseBinding)->i32;
 fn ql_dx12_native_sparse_image_bind(adapter:usize,token:u64,count:u32,records:*const SparseBinding,output:*mut TransferResult)->i32;
 fn ql_dx12_native_transfer_poll(adapter:usize,output:*mut TransferResult)->i32;
 fn ql_dx12_native_transfer_drain(adapter:usize,output:*mut TransferResult)->i32;
 fn ql_dx12_wddm_map_reserved_span(owner:usize,offset:u64,bytes:u64,allocation:u32,heap_offset:u64,heap_bytes:u64,accepted:*mut u32)->i32;
}
fn alloc<T>(n:usize)->Result<usize,i32>{let bytes=n.checked_mul(core::mem::size_of::<T>()).ok_or(NO_MEMORY)?;let p=unsafe{ql_dx12_native_recording_allocate(bytes)};if p.is_null(){Err(NO_MEMORY)}else{Ok(p as usize)}}
fn free(p:usize){if p!=0{unsafe{ql_dx12_native_recording_free((p as *mut u8).cast());}}}
unsafe fn map<'a>(p:usize)->&'a mut Mapping{unsafe{&mut *(p as *mut Mapping)}}
unsafe fn tile(p:usize,i:usize)->Tile{unsafe{(p as *const Tile).add(i).read()}}
unsafe fn put(p:usize,i:usize,t:Tile){unsafe{(p as *mut Tile).add(i).write(t);}}
fn empty(n:usize)->Result<usize,i32>{let p=alloc::<Tile>(n)?;for i in 0..n{unsafe{put(p,i,Tile::NULL);}}Ok(p)}
fn drop_tiles(p:usize,n:usize){if p==0{return;}for i in 0..n{if let Some(h)=unsafe{tile(p,i)}.heap{native_resources::release_image_heap(h);}}free(p);}
fn shape_supported(s:&ImageShape)->bool{s.layout==2&&s.supported(2)&&matches!(s.resource_type,IMAGE_RESOURCE_TEXTURE2D|IMAGE_RESOURCE_TEXTURE3D)&&s.sample_count==1&&s.sample_quality==0&&s.linear_layout==0&&(!s.is_depth()||matches!(s.format,39|40|53|55))&&!formats::rgb32(s.format)&&!formats::packed_rgb(s.format)}
pub(super) fn query(device:usize,cookie:u64,s:&ImageShape)->Result<[u64;4],i32>{if !shape_supported(s){return Err(INVALID);}let lease=native_objects::retain_device_query(device,cookie)?;let adapter=lease.adapter();let mut facts=[0;4];let status=unsafe{ql_dx12_native_sparse_image_create(adapter,&s.request(),s.mip_levels,core::ptr::null_mut(),facts.as_mut_ptr())};native_objects::release_device_query(lease);if status<0{Err(status)}else{Ok(facts)}}
pub(super) fn create(adapter:usize,s:&ImageShape)->Result<(ImageResult,usize),i32>{
 let mut image=ImageResult::default();let mut facts=[0;4];let status=unsafe{ql_dx12_native_sparse_image_create(adapter,&s.request(),s.mip_levels,&mut image,facts.as_mut_ptr())};if status<0{return Err(status);}
 let result=(||{let n=usize::try_from(facts[3]).map_err(|_|NO_MEMORY)?;if n==0||n>u32::MAX as usize{return Err(NO_MEMORY);}let p=alloc::<Mapping>(1)?;let current=match empty(n){Ok(v)=>v,Err(e)=>{free(p);return Err(e)}};unsafe{(p as *mut Mapping).write(Mapping{current,prospective:0,count:n,ready:false,target:0,uncertain:false});}Ok((image,p))})();
 if result.is_err(){let _=unsafe{ql_dx12_native_image_destroy(adapter,image.token)};}result
}
pub(super) unsafe fn bytes(p:usize)->u64{unsafe{map(p).count as u64*IMAGE_HEAP_ALIGNMENT}}
pub(super) unsafe fn ready_locked(p:Pair)->Result<(),i32>{let m=unsafe{map(p.sparse)};if !m.ready||m.prospective!=0{return Err(BUSY);}for i in 0..m.count{if let Some(h)=unsafe{tile(m.current,i)}.heap{unsafe{native_resources::image_heap_available_locked(h)}?;}}Ok(())}
pub(super) unsafe fn names_pair_locked(p:Pair,allocation:u32)->bool{if p.sparse==0||allocation==0{return false;}let m=unsafe{map(p.sparse)};for table in [m.current,m.prospective]{if table!=0{for i in 0..m.count{if unsafe{tile(table,i)}.heap.is_some_and(|h|h.allocation==allocation){return true;}}}}false}
fn wrap(l:Lease)->ImagePlacementLease{ImagePlacementLease{index:l.index,cookie:l.generation,sequence:l.sequence,offset:0,started:false,heap:None,source:None,zero:false,sparse:Some(l)}}
fn pin(device:usize,cookie:u64,resource:usize,generation:u64,source:Option<(usize,u64,u32,u32,u32)>)->Result<Lease,i32>{
 native_objects::with_device_admission(device,cookie,||{let r=unsafe{&mut *REGISTRY.0.get()};let index=r.iter().position(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation).ok_or(INVALID)?;let p=r[index];if p.sparse==0||!p.reserved{return Err(INVALID);}if (p.operating&&p.mapping_references==0)||p.offered||p.references==u32::MAX||p.mapping_references==u32::MAX{return Err(BUSY);}
 let source=if let Some((resource,generation,first,destination,count))=source{let i=r.iter().position(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation).ok_or(INVALID)?;let s=r[i];if s.sparse==0||(s.resource_type,s.width,s.height,s.depth_or_array,s.format,s.mip_levels,s.resource_flags)!=(p.resource_type,p.width,p.height,p.depth_or_array,p.format,p.mip_levels,p.resource_flags){return Err(INVALID);}if u64::from(first)+u64::from(count)>unsafe{map(s.sparse)}.count as u64||u64::from(destination)+u64::from(count)>unsafe{map(p.sparse)}.count as u64{return Err(INVALID);}if (s.operating&&s.mapping_references==0)||s.offered||s.references==u32::MAX||s.mapping_references==u32::MAX{return Err(BUSY);}Some((i,generation,first,destination,count))}else{None};
 let sequence=p.mapping_sequence.checked_add(1).ok_or(NO_MEMORY)?;r[index].mapping_sequence=sequence;r[index].references+=1;r[index].mapping_references+=1;if let Some((i,_,_,_,_))=source&&i!=index{r[i].references+=1;r[i].mapping_references+=1;}
 Ok(Lease{index,generation,sequence,heap:None,source,updates:0,count:0,cursor:0,waiting:false,accepted:false,submitted:false,validated:false,bound:false})})
}
pub unsafe fn retain_update(device:usize,cookie:u64,resource:usize,generation:u64,heap:usize,heap_cookie:u64,count:u32,updates:*const Update)->Result<ImagePlacementLease,i32>{
 if count==0||updates.is_null(){return Err(INVALID);}let mut l=pin(device,cookie,resource,generation,None)?;let setup=(||{l.updates=alloc::<Update>(count as usize)?;l.count=count as usize;let p=with_registry(|r|r[l.index]);let whole=unsafe{map(p.sparse)}.count as u64;let mut needed=0;
 for i in 0..count as usize{let u=unsafe{updates.add(i).read()};if u.reserved!=0||u.count==0||!matches!(u.flags,0|1|2|4)||u64::from(u.tile)+u64::from(u.count)>whole{return Err(INVALID);}if matches!(u.flags,0|4){let n=if u.flags==4{1}else{u64::from(u.count)};needed=needed.max(u.heap_tile.checked_add(n).and_then(|v|v.checked_mul(IMAGE_HEAP_ALIGNMENT)).ok_or(INVALID)?);}unsafe{(l.updates as *mut Update).add(i).write(u);}}
 if needed!=0{l.heap=Some(native_resources::retain_image_heap(device,cookie,heap,heap_cookie,p.resource_flags,0,needed)?);}Ok(())})();if let Err(e)=setup{release(l);return Err(e);}Ok(wrap(l))
}
pub fn retain_copy(device:usize,cookie:u64,destination:usize,generation:u64,first:u32,source:usize,source_generation:u64,source_first:u32,count:u32)->Result<ImagePlacementLease,i32>{if count==0{return Err(INVALID);}pin(device,cookie,destination,generation,Some((source,source_generation,source_first,first,count))).map(wrap)}
pub(super) fn retain_whole(device:usize,cookie:u64,resource:usize,generation:u64,heap:usize,heap_cookie:u64,offset:u64,tiles:u32)->Result<ImagePlacementLease,i32>{let n=with_registry(|r|r.iter().find(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation).filter(|p|p.sparse!=0).map(|p|unsafe{map(p.sparse)}.count as u32)).ok_or(INVALID)?;if offset%IMAGE_HEAP_ALIGNMENT!=0||(tiles!=0&&tiles!=n){return Err(INVALID);}let u=Update{tile:0,count:n,flags:if heap==0{1}else{0},reserved:0,heap_tile:offset/IMAGE_HEAP_ALIGNMENT};unsafe{retain_update(device,cookie,resource,generation,heap,heap_cookie,1,&u)}}
fn stage(l:&mut Lease)->Result<(),i32>{
 let count=with_registry(|r|unsafe{map(r[l.index].sparse)}.count);let next=empty(count)?;
 let result=with_registry(|r|{let p=r[l.index];let m=unsafe{map(p.sparse)};if p.operating||p.pending_mapping!=0||p.references!=p.mapping_references+p.recording_references{return Err(BUSY);}if let Some((i,_,_,_,_))=l.source{let s=r[i];if s.operating||s.offered||s.pending_mapping!=0{return Err(BUSY);}}
 m.prospective=next;
 for i in 0..m.count{let mut t=unsafe{tile(m.current,i)};
  if let Some((source,_,first,destination,n))=l.source{if n==0{for j in 0..l.count{let u=unsafe{(l.updates as *const Update).add(j).read()};if i==u.tile as usize{t=unsafe{tile(map(r[source].sparse).current,u.heap_tile as usize)};}}}else if i>=destination as usize&&i<(u64::from(destination)+u64::from(n))as usize{t=unsafe{tile(map(r[source].sparse).current,first as usize+i-destination as usize)};}}
  else{for j in 0..l.count{let u=unsafe{(l.updates as *const Update).add(j).read()};if i<u.tile as usize||i>=(u64::from(u.tile)+u64::from(u.count))as usize||u.flags==2{continue;}t=if u.flags==1{Tile::NULL}else{Tile{heap:l.heap,offset:(u.heap_tile+if u.flags==4{0}else{(i-u.tile as usize)as u64})*IMAGE_HEAP_ALIGNMENT}};}}
  if let Some(h)=t.heap{t.heap=Some(unsafe{native_resources::clone_image_heap_locked(h)}?);}unsafe{put(next,i,t);}
 }r[l.index].pending_mapping=l.sequence;Ok(())});
 if result.is_err(){let(p,n)=with_registry(|r|{let m=unsafe{map(r[l.index].sparse)};if m.prospective==next{m.prospective=0;}(next,m.count)});drop_tiles(p,n);}result
}
fn records(p:Pair)->Result<usize,i32>{let m=unsafe{map(p.sparse)};let records=alloc::<SparseBinding>(m.count)?;let valid=with_registry(|_|{for i in 0..m.count{let t=unsafe{tile(m.prospective,i)};if let Some(h)=t.heap{unsafe{native_resources::image_heap_available_locked(h)}?;}unsafe{(records as *mut SparseBinding).add(i).write(SparseBinding{offset:i as u64*IMAGE_HEAP_ALIGNMENT,heap:t.heap.map_or(0,|h|h.token),heap_offset:t.offset,bytes:IMAGE_HEAP_ALIGNMENT});}}Ok(())});if let Err(e)=valid{free(records);return Err(e);}Ok(records)}
pub(super) fn service(l:&mut Lease)->i32{
 let p=with_registry(|r|r[l.index]);assert!(p.state==State::Live&&p.claim.resource_cookie==l.generation);
 if p.pending_mapping==0{if let Err(e)=stage(l){return e;}}
 if p.pending_mapping!=0&&p.pending_mapping!=l.sequence{return BUSY;}let m=unsafe{map(p.sparse)};
 if !l.validated{let records=match records(p){Ok(v)=>v,Err(e)=>return e};let status=unsafe{ql_dx12_native_sparse_image_validate(p.claim.adapter,p.token,m.count as u32,records as *const SparseBinding)};free(records);if status<0{return status;}l.validated=true;}
 // Establish the layout while all pages are still unbound. UNDEFINED may
 // discard bound contents even without an explicit clear; alias mappings must
 // therefore happen only after this separate real layout receipt completes.
 if !m.ready{let mut result=TransferResult::default();let status=unsafe{ql_dx12_native_image_initialize(p.claim.adapter,p.token,&mut result)};m.target=result.submitted;m.uncertain=result.attempted!=0&&!initialization_observed(status,result);if result.attempted!=0&&!initialization_observed(status,result){l.accepted=true;}if !initialization_observed(status,result){return if status<0{status}else{FAIL};}m.ready=true;m.target=0;return BUSY;}
 if l.submitted{let mut result=TransferResult::default();let status=unsafe{ql_dx12_native_transfer_poll(p.claim.adapter,&mut result)};if status<0{return status;}if result.completed<m.target{return BUSY;}m.target=0;l.submitted=false;l.bound=true;}
 if l.bound{
  let old=with_registry(|r|{let p=&mut r[l.index];let m=unsafe{map(p.sparse)};let old=m.current;m.current=m.prospective;m.prospective=0;m.uncertain=false;p.pending_mapping=0;old});drop_tiles(old,m.count);return 0;
 }
 if l.waiting{let status=unsafe{ql_dx12_wddm_poll_reserved(p.wddm_owner)};if status<0{return status;}l.waiting=false;l.cursor+=1;}
 while l.cursor<m.count{let t=unsafe{tile(m.prospective,l.cursor)};let held=with_registry(|r|{let p=&mut r[l.index];if p.operating{return Err(BUSY);}if let Some(h)=t.heap{unsafe{native_resources::image_heap_available_locked(h)}?;}p.operating=true;Ok(())});if let Err(e)=held{return e;}let mut accepted=0;let(a,o,n)=t.heap.map_or((0,0,0),|h|(h.allocation,t.offset,h.bytes));
  let status=unsafe{ql_dx12_wddm_map_reserved_span(p.wddm_owner,l.cursor as u64*IMAGE_HEAP_ALIGNMENT,IMAGE_HEAP_ALIGNMENT,a,o,n,&mut accepted)};with_registry(|r|r[l.index].operating=false);if accepted!=0{l.accepted=true;}if status<0{if status==BUSY&&accepted!=0{l.waiting=true;}return status;}l.cursor+=1;
 }
 let records=match records(p){Ok(v)=>v,Err(e)=>return e};let mut result=TransferResult::default();let status=unsafe{ql_dx12_native_sparse_image_bind(p.claim.adapter,p.token,m.count as u32,records as *const SparseBinding,&mut result)};free(records);
 if result.attempted!=0{l.accepted=true;m.target=result.submitted;m.uncertain=result.accepted!=1;l.submitted=result.accepted==1;}if status<0{return status;}if result.accepted!=1{return FAIL;}
 // Observe the binding receipt before committing the prospective heap owners.
 return BUSY;
}
pub(super) fn pending(l:&Lease)->bool{l.accepted||l.submitted}
pub(super) unsafe fn names_locked(l:&Lease,allocation:u32)->bool{
 if allocation==0{return false;}let r=unsafe{&*REGISTRY.0.get()};let p=r[l.index];if unsafe{names_pair_locked(p,allocation)}{return true;}if l.heap.is_some_and(|h|h.allocation==allocation){return true;}if let Some((i,_,_,_,_))=l.source{return unsafe{names_pair_locked(r[i],allocation)};}false
}
pub(super) fn release(l:Lease){
 if !l.accepted{let(p,n)=with_registry(|r|{let p=&mut r[l.index];let m=unsafe{map(p.sparse)};if p.pending_mapping==l.sequence{p.pending_mapping=0;let at=m.prospective;m.prospective=0;(at,m.count)}else{(0,0)}});drop_tiles(p,n);}
 if let Some(h)=l.heap{native_resources::release_image_heap(h);}free(l.updates);with_registry(|r|{let p=&mut r[l.index];assert!(p.state==State::Live&&p.claim.resource_cookie==l.generation&&p.references!=0&&p.mapping_references!=0);p.references-=1;p.mapping_references-=1;if let Some((i,g,_,_,_))=l.source&&i!=l.index{let p=&mut r[i];assert!(p.claim.resource_cookie==g&&p.references!=0&&p.mapping_references!=0);p.references-=1;p.mapping_references-=1;}});
}
pub(super) fn drain(p:Pair)->i32{let m=unsafe{map(p.sparse)};if m.target==0&&!m.uncertain{return 0;}let mut result=TransferResult::default();let status=unsafe{ql_dx12_native_transfer_drain(p.claim.adapter,&mut result)};if result.drain_complete==1{0}else if status<0{status}else{BUSY}}
pub(super) fn destroy(p:Pair){let m=unsafe{map(p.sparse)};drop_tiles(m.current,m.count);drop_tiles(m.prospective,m.count);free(p.sparse);}
pub(super) fn active(device:usize,cookie:u64,resource:usize,generation:u64)->bool{with_registry(|r|r.iter().any(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation&&p.sparse!=0))}
/// Readonly flattening of D3D standard tile coordinates,with no opaque Vulkan
/// allocation-size inference. The C range splitter captures one logical tile.
#[unsafe(no_mangle)]pub unsafe extern "C" fn ql_dx12_native_sparse_image_tile_at(device:usize,cookie:u64,resource:usize,generation:u64,input:*const u32,n:u32,output:*mut u32)->i32{
 if input.is_null()||output.is_null(){return INVALID;}let mut a=[0u32;9];for(i,v)in a.iter_mut().enumerate(){*v=unsafe{input.add(i).read()};}
 let result=with_registry(|r|{let p=r.iter().find(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation&&p.sparse!=0).ok_or(0x80004002u32 as i32)?;
 let (bw,bh,bytes)=formats::copy_geometry(p.format).ok_or(INVALID)?;let volume=p.resource_type==IMAGE_RESOURCE_TEXTURE3D;
 let tile=if volume{match(bw,bh,bytes){(1,1,1)=>[64,32,32],(1,1,2)=>[32,32,32],(1,1,4)=>[32,32,16],(1,1,8)=>[32,16,16],(1,1,16)=>[16,16,16],(4,4,8)=>[128,64,16],(4,4,16)=>[64,64,16],_=>return Err(INVALID)}}else{match(bw,bh,bytes){(1,1,1)=>[256,256,1],(1,1,2)=>[256,128,1],(1,1,4)=>[128,128,1],(1,1,8)=>[128,64,1],(1,1,16)=>[64,64,1],(4,4,8)=>[512,256,1],(4,4,16)=>[256,256,1],_=>return Err(INVALID)}};
 let layers=if volume{1}else{p.depth_or_array};let grid=|mip:u32|[(p.width>>mip).max(1).div_ceil(tile[0]),(p.height>>mip).max(1).div_ceil(tile[1]),if volume{(p.depth_or_array>>mip).max(1).div_ceil(tile[2])}else{1}];let tiles=|mip:u32|grid(mip).iter().map(|v|u64::from(*v)).product::<u64>();let per_layer:u64=(0..p.mip_levels).map(tiles).sum();
 if a[3]>=p.mip_levels*layers||a[5]>1{return Err(INVALID);}let mip=a[3]%p.mip_levels;let layer=a[3]/p.mip_levels;let g=grid(mip);if a[0]>=g[0]||a[1]>=g[1]||a[2]>=g[2]{return Err(INVALID);}let start=u64::from(layer)*per_layer+(0..mip).map(tiles).sum::<u64>()+u64::from(a[0])+u64::from(g[0])*(u64::from(a[1])+u64::from(g[1])*u64::from(a[2]));
 let at=if a[5]==0{if a[4]==0||n>=a[4]||start+u64::from(a[4])>per_layer*u64::from(layers){return Err(INVALID);}start+u64::from(n)}else{let count=a[6].checked_mul(a[7]).and_then(|v|v.checked_mul(a[8])).ok_or(INVALID)?;if count==0||n>=count||a[6]>g[0]-a[0]||a[7]>g[1]-a[1]||a[8]>g[2]-a[2]||(!volume&&a[8]!=1){return Err(INVALID);}start+u64::from(n%a[6])+u64::from(g[0])*(u64::from((n/a[6])%a[7])+u64::from(g[1])*u64::from(n/a[6]/a[7]))};u32::try_from(at).map_err(|_|INVALID)});
 match result{Ok(at)=>{unsafe{output.write(at);}0},Err(e)=>e}
}

#[unsafe(no_mangle)]pub extern "C" fn ql_dx12_native_sparse_image_tiles(device:usize,cookie:u64,resource:usize,generation:u64)->u32{with_registry(|r|r.iter().find(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation&&p.sparse!=0).map_or(0,|p|unsafe{map(p.sparse)}.count as u32))}
pub unsafe fn retain_copy_tiles(device:usize,cookie:u64,destination:usize,generation:u64,source:usize,source_generation:u64,count:u32,updates:*const Update)->Result<ImagePlacementLease,i32>{
 if count==0||updates.is_null(){return Err(INVALID);}let mut l=pin(device,cookie,destination,generation,Some((source,source_generation,0,0,0)))?;
 let setup=(||{l.updates=alloc::<Update>(count as usize)?;l.count=count as usize;let(d,s)=with_registry(|r|(unsafe{map(r[l.index].sparse)}.count,unsafe{map(r[l.source.unwrap().0].sparse)}.count));for i in 0..count as usize{let u=unsafe{updates.add(i).read()};if u.count!=1||u.flags!=5||u.reserved!=0||u.tile as usize>=d||u.heap_tile>=s as u64{return Err(INVALID);}unsafe{(l.updates as *mut Update).add(i).write(u);}}Ok(())})();if let Err(e)=setup{release(l);return Err(e);}Ok(wrap(l))
}
