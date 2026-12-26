//! Real sparse buffer mappings owned by the existing resource and queue leases.
//! Tile entries name physical heap generations; no contents or global map exists.
use super::*;
const NONE:usize=usize::MAX;
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct Update{pub tile:u32,pub count:u32,pub flags:u32,pub reserved:u32,pub heap_tile:u64}
const _:()=assert!(core::mem::size_of::<Update>()==24);
#[derive(Clone,Copy)]
struct Tile{heap:usize,generation:u64,offset:u64}
impl Tile{const NULL:Self=Self{heap:NONE,generation:0,offset:0};}
struct Mapping{token:u64,tiles:usize,current:usize,prospective:usize,id:u64,target:u64,uncertain:bool}
pub(super) struct Lease{
    resource:usize,generation:u64,id:u64,heap:Option<(usize,u64)>,
    source:Option<(usize,u64,u32,u32,u32)>,updates:usize,count:usize,
    staged:usize,current_owned:bool,token_owned:bool,published:bool,
    cursor:usize,span_tiles:usize,waiting:bool,os_accepted:bool,submitted:bool,validated:bool,
}
unsafe extern "C"{
 fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
 fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
 fn ql_dx12_native_sparse_buffer_support(adapter:usize,bytes:u64)->i32;
 fn ql_dx12_native_sparse_buffer_create(adapter:usize,bytes:u64,token:*mut u64)->i32;
 fn ql_dx12_native_sparse_buffer_validate(adapter:usize,token:u64,count:u32,records:*const resources::SparseBinding)->i32;
 fn ql_dx12_native_sparse_buffer_bind(adapter:usize,token:u64,count:u32,records:*const resources::SparseBinding,output:*mut TransferResult)->i32;
 fn ql_dx12_native_transfer_poll(adapter:usize,output:*mut TransferResult)->i32;
 fn ql_dx12_native_transfer_drain(adapter:usize,output:*mut TransferResult)->i32;
 fn ql_dx12_wddm_map_reserved_span(owner:usize,resource_offset:u64,bytes:u64,allocation:u32,offset:u64,allocation_bytes:u64,accepted:*mut u32)->i32;
}
fn allocate<T>(count:usize)->Result<usize,i32>{
 let bytes=count.checked_mul(core::mem::size_of::<T>()).ok_or(E_OUTOFMEMORY)?;
 let p=unsafe{ql_dx12_native_recording_allocate(bytes)};
 if p.is_null(){Err(E_OUTOFMEMORY)}else{Ok(p as usize)}
}
fn free(p:usize){if p!=0{unsafe{ql_dx12_native_recording_free(p as *mut core::ffi::c_void)}}}
unsafe fn mapping<'a>(p:usize)->&'a mut Mapping{unsafe{&mut *(p as *mut Mapping)}}
unsafe fn tile(p:usize,i:usize)->Tile{unsafe{(p as *const Tile).add(i).read()}}
unsafe fn put(p:usize,i:usize,value:Tile){unsafe{(p as *mut Tile).add(i).write(value)}}
unsafe fn update(l:&Lease,i:usize)->Update{unsafe{(l.updates as *const Update).add(i).read()}}
fn drop_tiles(p:usize,count:usize){
 if p==0{return;}
 with_registry(|r|for i in 0..count{let t=unsafe{tile(p,i)};if t.heap!=NONE{let h=&mut r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);h.references-=1;}});
 free(p);
}
/// Called only under the common policy lock. A pending mapping is never used
/// by a consumer; Offer inspection deliberately also sees prospective owners.
unsafe fn current_tile(r:&Registry,p:Pair,i:usize)->Result<Tile,i32>{
 if p.sparse!=0{let m=unsafe{mapping(p.sparse)};if i>=m.tiles{return Err(E_INVALIDARG);}return Ok(unsafe{tile(m.current,i)});}
 if let Some((heap,generation))=p.placement_parent{
  let h=r.pairs[heap];assert!(h.state==State::Live&&h.claim.heap_cookie==generation&&h.references!=0);
  return Ok(Tile{heap,generation,offset:p.base_offset.checked_add((i as u64)*HEAP_ALIGNMENT).ok_or(E_INVALIDARG)?});
 }
 Ok(Tile::NULL)
}
unsafe fn retain_tile(r:&mut Registry,t:Tile)->Result<Tile,i32>{
 if t.heap!=NONE{let h=&mut r.pairs[t.heap];if h.state!=State::Live||h.claim.heap_cookie!=t.generation{return Err(E_INVALIDARG);}if h.operating{return Err(BUSY);}h.references=h.references.checked_add(1).ok_or(E_OUTOFMEMORY)?;}Ok(t)
}
fn wrap(l:Lease)->PlacementLease{PlacementLease{id:l.id,resource:l.resource,resource_cookie:l.generation,heap:NONE,heap_cookie:0,offset:0,started:false,heap_pin:false,zero:false,source:None,sparse:Some(l)}}
fn pin(device:usize,cookie:u64,resource:usize,generation:u64,heap:usize,heap_cookie:u64,source:Option<(usize,u64,u32,u32,u32)>)->Result<Lease,i32>{
 let identity=native_objects::with_device_admission(device,cookie,||{
  let r=unsafe{&mut *REGISTRY.0.get()};
  let index=r.pairs.iter().position(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation).ok_or(E_INVALIDARG)?;
  let p=r.pairs[index];if !p.reserved||p.parent.is_some(){return Err(E_INVALIDARG);}
  if (p.operating&&p.mapping_references==0)||p.references==u32::MAX||p.mapping_references==u32::MAX{return Err(BUSY);}
  let heap=if heap==0{None}else{let i=owned(r,device,cookie,heap,heap_cookie).ok_or(E_INVALIDARG)?;let h=r.pairs[i];if h.resource!=0||h.kind!=resources::DEFAULT||h.heap_class!=HEAP_BUFFERS||h.token==0{return Err(E_INVALIDARG);}if h.operating||h.offered||h.references==u32::MAX{return Err(BUSY);}Some((i,heap_cookie))};
  let source=if let Some((storage,generation,first,destination,count))=source{
   let i=r.pairs.iter().position(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==storage&&p.claim.resource_cookie==generation).ok_or(E_INVALIDARG)?;
   let s=r.pairs[i];if !s.reserved||s.parent.is_some()||u64::from(first+count)*HEAP_ALIGNMENT>s.heap_bytes||u64::from(destination+count)*HEAP_ALIGNMENT>p.heap_bytes{return Err(E_INVALIDARG);}
   if (s.operating&&s.mapping_references==0)||s.references==u32::MAX||s.mapping_references==u32::MAX{return Err(BUSY);}Some((i,generation,first,destination,count))
  }else{None};
  let id=r.next_mapping;r.next_mapping=id.checked_add(1).ok_or(E_OUTOFMEMORY)?;
  r.pairs[index].references+=1;r.pairs[index].mapping_references+=1;
  if let Some((i,_))=heap{r.pairs[i].references+=1;}
  if let Some((i,_,_,_,_))=source&&i!=index{r.pairs[i].references+=1;r.pairs[i].mapping_references+=1;}
  Ok((index,p.claim.adapter,p.heap_bytes,id,heap,source))
 })?;
 let (index,adapter,bytes,id,heap,source)=identity;
 let lease=Lease{resource:index,generation,id,heap,source,updates:0,count:0,staged:0,current_owned:false,token_owned:false,published:false,cursor:0,span_tiles:0,waiting:false,os_accepted:false,submitted:false,validated:false};
 let status=unsafe{ql_dx12_native_sparse_buffer_support(adapter,bytes)};
 if status<0{release(lease);return Err(status);}Ok(lease)
}
pub unsafe fn retain_update(device:usize,cookie:u64,resource:usize,generation:u64,heap:usize,heap_cookie:u64,count:u32,updates:*const Update)->Result<PlacementLease,i32>{
 if count==0||updates.is_null(){return Err(E_INVALIDARG);}
 let memory=allocate::<Update>(count as usize)?;
 for i in 0..count as usize{unsafe{(memory as *mut Update).add(i).write(updates.add(i).read())};}
 let mut l=match pin(device,cookie,resource,generation,heap,heap_cookie,None){Ok(l)=>l,Err(e)=>{free(memory);return Err(e)}};
 l.updates=memory;l.count=count as usize;
 let valid=with_registry(|r|{let p=r.pairs[l.resource];for i in 0..l.count{let u=unsafe{update(&l,i)};
  if u.reserved!=0||u.count==0||!matches!(u.flags,0|1|2|4)||u64::from(u.tile)+u64::from(u.count)>p.heap_bytes/HEAP_ALIGNMENT{return Err(E_INVALIDARG);}
  if matches!(u.flags,0|4){let Some((h,_))=l.heap else{return Err(E_INVALIDARG)};let tiles=if u.flags==4{1}else{u64::from(u.count)};
   if u.heap_tile.checked_add(tiles).and_then(|n|n.checked_mul(HEAP_ALIGNMENT)).is_none_or(|end|end>r.pairs[h].heap_bytes){return Err(E_INVALIDARG);}}
 }Ok(())});
 if let Err(e)=valid{release(l);return Err(e);}Ok(wrap(l))
}
pub fn retain_copy(device:usize,cookie:u64,destination:usize,destination_generation:u64,first:u32,source:usize,source_generation:u64,source_first:u32,count:u32)->Result<PlacementLease,i32>{
 if count==0||first.checked_add(count).is_none()||source_first.checked_add(count).is_none(){return Err(E_INVALIDARG);}
 pin(device,cookie,destination,destination_generation,0,0,Some((source,source_generation,source_first,first,count))).map(wrap)
}
fn bindings(l:&Lease)->Result<usize,i32>{
 let m=unsafe{mapping(l.staged)};let records=allocate::<resources::SparseBinding>(m.tiles)?;
 let status=with_registry(|r|{
  for i in 0..m.tiles{let t=unsafe{tile(m.prospective,i)};let heap=if t.heap==NONE{0}else{let h=r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);if h.operating||h.offered{return Err(BUSY);}h.token};
   unsafe{(records as *mut resources::SparseBinding).add(i).write(resources::SparseBinding{offset:(i as u64)*HEAP_ALIGNMENT,heap,heap_offset:t.offset,bytes:HEAP_ALIGNMENT})};
  }Ok(())
 });
 if let Err(e)=status{free(records);return Err(e);}Ok(records)
}
fn stage(l:&mut Lease)->Result<(),i32>{
 let p=with_registry(|r|{let p=r.pairs[l.resource];if p.operating||p.pending_mapping!=0{return Err(BUSY);}if let Some((i,g,_,_,_))=l.source{let s=r.pairs[i];if s.claim.resource_cookie!=g{return Err(E_INVALIDARG);}if s.operating||s.pending_mapping!=0{return Err(BUSY);}}Ok(p)})?;
 let count=(p.heap_bytes/HEAP_ALIGNMENT)as usize;
 let next=allocate::<Tile>(count)?;for i in 0..count{unsafe{put(next,i,Tile::NULL)}}
 let current=match allocate::<Tile>(count){Ok(v)=>v,Err(e)=>{free(next);return Err(e)}};
 for i in 0..count{unsafe{put(current,i,Tile::NULL)}}
 let mut filled=0;
 let copied=with_registry(|r|{for i in 0..count{let t=unsafe{current_tile(r,p,i)}?;let t=unsafe{retain_tile(r,t)}?;unsafe{put(current,i,t)};filled+=1;}Ok::<(),i32>(())});
 if let Err(e)=copied{drop_tiles(current,filled);free(next);return Err(e);}l.current_owned=true;
 let mut filled=0;let result=with_registry(|r|{
  for i in 0..count{let t=unsafe{retain_tile(r,tile(current,i))}?;unsafe{put(next,i,t)};filled+=1;}
  let replace=|r:&mut Registry,index:usize,value:Tile|->Result<(),i32>{
   let held=unsafe{retain_tile(r,value)}?;let old=unsafe{tile(next,index)};if old.heap!=NONE{let h=&mut r.pairs[old.heap];assert!(h.claim.heap_cookie==old.generation&&h.references!=0);h.references-=1;}unsafe{put(next,index,held)};Ok(())
  };
  if let Some((source,_,first,destination,n))=l.source{
   let src=r.pairs[source];for i in 0..n as usize{let value=unsafe{current_tile(r,src,first as usize+i)}?;replace(r,destination as usize+i,value)?;}
  }else{for i in 0..l.count{let u=unsafe{update(l,i)};if u.flags==2{continue;}
   for j in 0..u.count{let value=if u.flags==1{Tile::NULL}else{let(h,generation)=l.heap.ok_or(E_INVALIDARG)?;Tile{heap:h,generation,offset:(u.heap_tile+if u.flags==4{0}else{u64::from(j)})*HEAP_ALIGNMENT}};replace(r,(u.tile+j)as usize,value)?;}
  }}Ok::<(),i32>(())
 });
 if let Err(e)=result{drop_tiles(next,filled);if l.current_owned{drop_tiles(current,count);l.current_owned=false;}return Err(e);}
 let state=match allocate::<Mapping>(1){Ok(v)=>v,Err(e)=>{drop_tiles(next,count);if l.current_owned{drop_tiles(current,count);l.current_owned=false;}return Err(e)}};
 let mut token=if p.sparse==0{0}else{unsafe{mapping(p.sparse).token}};
 if token==0{let status=unsafe{ql_dx12_native_sparse_buffer_create(p.claim.adapter,p.heap_bytes,&mut token)};if status<0{free(state);drop_tiles(next,count);if l.current_owned{drop_tiles(current,count);l.current_owned=false;}return Err(status);}l.token_owned=true;}
 unsafe{(state as *mut Mapping).write(Mapping{token,tiles:count,current,prospective:next,id:l.id,target:0,uncertain:false})};l.staged=state;
 Ok(())
}
fn publish(l:&mut Lease){
 if l.published{return;}
 let previous=with_registry(|r|{let p=&mut r.pairs[l.resource];assert!(p.state==State::Live&&p.claim.resource_cookie==l.generation&&p.pending_mapping==0);let old=p.sparse;p.sparse=l.staged;p.pending_mapping=l.id;old});
 // Snapshots retain their own physical entries. Replace only after the new
 // current+prospective owners exist, then retire the prior metadata owner.
 if previous!=0{let old=unsafe{mapping(previous)};assert!(old.prospective==0);drop_tiles(old.current,old.tiles);free(previous);}l.published=true;
}
fn same(a:Tile,b:Tile)->bool{a.heap==b.heap&&a.generation==b.generation&&a.offset==b.offset}
fn request(l:&mut Lease)->Option<(u64,u64,Tile)>{
 let m=unsafe{mapping(l.staged)};
 while l.cursor<m.tiles&&same(unsafe{tile(m.current,l.cursor)},unsafe{tile(m.prospective,l.cursor)}){l.cursor+=1;}
 if l.cursor==m.tiles{return None;}
 let first=unsafe{tile(m.prospective,l.cursor)};let mut end=l.cursor+1;
 while end<m.tiles{
  let t=unsafe{tile(m.prospective,end)};
  if same(t,unsafe{tile(m.current,end)})||t.heap!=first.heap||t.generation!=first.generation||
    (first.heap!=NONE&&t.offset!=first.offset+((end-l.cursor)as u64)*HEAP_ALIGNMENT){break;}
  end+=1;
 }
 l.span_tiles=end-l.cursor;
 Some(((l.cursor as u64)*HEAP_ALIGNMENT,(l.span_tiles as u64)*HEAP_ALIGNMENT,first))
}
fn advance(l:&mut Lease){l.cursor+=l.span_tiles;l.span_tiles=0;}
pub(super) fn service(l:&mut Lease)->i32{
 let p=with_registry(|r|r.pairs[l.resource]);
 if l.staged==0{
  if l.source.is_some_and(|(i,_,first,destination,_)|i==l.resource&&first==destination)||
    (l.source.is_none()&&(0..l.count).all(|i|unsafe{update(l,i).flags==2})){return 0;}
  if let Err(e)=stage(l){return e;}
 }
 if !l.published{
  let unchanged=with_registry(|r|{
   let root=r.pairs[l.resource];let m=unsafe{mapping(l.staged)};
   if root.pending_mapping!=0{return false;}
   if (!l.token_owned&&(root.sparse==0||unsafe{mapping(root.sparse).token}!=m.token))||(l.token_owned&&root.sparse!=0){return false;}
   for i in 0..m.tiles{if !same(unsafe{tile(m.current,i)},match unsafe{current_tile(r,root,i)}{Ok(t)=>t,Err(_)=>return false}){return false;}}
   if let Some((i,_,first,destination,n))=l.source{for j in 0..n as usize{let t=match unsafe{current_tile(r,r.pairs[i],first as usize+j)}{Ok(t)=>t,Err(_)=>return false};if !same(t,unsafe{tile(m.prospective,destination as usize+j)}){return false;}}}
   true
  });
  if !unchanged{discard_staged(l);return BUSY;}
 }
 if !l.validated{
  let records=match bindings(l){Ok(v)=>v,Err(e)=>return e};let m=unsafe{mapping(l.staged)};
  let status=unsafe{ql_dx12_native_sparse_buffer_validate(p.claim.adapter,m.token,m.tiles as u32,records as *const resources::SparseBinding)};free(records);
  if status<0{return status;}l.validated=true;
 }
 if l.submitted{
  let m=unsafe{mapping(l.staged)};let mut completed=TransferResult::default();let status=unsafe{ql_dx12_native_transfer_poll(p.claim.adapter,&mut completed)};
  if status<0{return status;}if completed.completed<m.target{return BUSY;}
  return commit(l);
 }
 if l.waiting{let status=unsafe{ql_dx12_wddm_poll_reserved(p.wddm_owner)};if status<0{return status;}l.waiting=false;advance(l);}
 loop{
  let Some((offset,bytes,t))=request(l)else{break;};
  if bytes==0{advance(l);continue;}
  let held=with_registry(|r|{
   let p=&mut r.pairs[l.resource];if p.operating{return Err(BUSY);}p.operating=true;
   if t.heap==NONE{return Ok((0,0,0));}let h=&mut r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);
   if h.operating||h.offered{r.pairs[l.resource].operating=false;return Err(BUSY);}h.operating=true;
   Ok((unsafe{ql_dx12_wddm_image_allocation(h.wddm_owner)},t.offset,h.heap_bytes))
  });
  let(allocation,heap_offset,heap_bytes)=match held{Ok(v)=>v,Err(e)=>return e};let mut accepted=0;
  let status=unsafe{ql_dx12_wddm_map_reserved_span(p.wddm_owner,offset,bytes,allocation,heap_offset,heap_bytes,&mut accepted)};
  with_registry(|r|{r.pairs[l.resource].operating=false;if t.heap!=NONE{r.pairs[t.heap].operating=false;}});
  if accepted!=0{publish(l);l.os_accepted=true;}
  if status<0{if status==BUSY&&accepted!=0{l.waiting=true;}return status;}advance(l);
 }
 let records=match bindings(l){Ok(v)=>v,Err(e)=>return e};let m=unsafe{mapping(l.staged)};let mut result=TransferResult::default();
 let status=unsafe{ql_dx12_native_sparse_buffer_bind(p.claim.adapter,m.token,m.tiles as u32,records as *const resources::SparseBinding,&mut result)};free(records);
 if result.attempted!=0{publish(l);m.target=result.submitted;m.uncertain=result.accepted!=1;l.submitted=result.accepted==1;}
 if status<0{return status;}
 if result.accepted!=1{return E_INVALIDARG;}
 if result.completed<result.submitted{return BUSY;}
 commit(l)
}
fn commit(l:&mut Lease)->i32{
 let (old,count)=with_registry(|r|{
  let p=&mut r.pairs[l.resource];let m=unsafe{mapping(l.staged)};assert!(p.sparse==l.staged&&p.pending_mapping==l.id&&m.id==l.id&&m.prospective!=0);
  let old=m.current;m.current=m.prospective;m.prospective=0;m.target=0;m.uncertain=false;
  p.token=m.token;p.base_offset=0;p.pending_mapping=0;
  if let Some((i,g))=p.placement_parent.take(){let h=&mut r.pairs[i];assert!(h.claim.heap_cookie==g&&h.references!=0);h.references-=1;}
  (old,m.tiles)
 });
 drop_tiles(old,count);0
}
pub(super) fn pending(l:&Lease)->bool{l.os_accepted||l.submitted}
fn discard_staged(l:&mut Lease){
 if l.staged==0||l.published{return;}
 let m=unsafe{mapping(l.staged)};drop_tiles(m.prospective,m.tiles);if l.current_owned{drop_tiles(m.current,m.tiles);}
 if l.token_owned{let adapter=with_registry(|r|r.pairs[l.resource].claim.adapter);let _=unsafe{ql_dx12_native_buffer_destroy(adapter,m.token)};}
 free(l.staged);l.staged=0;l.current_owned=false;l.token_owned=false;l.validated=false;l.cursor=0;l.span_tiles=0;
}
pub(super) fn release(mut l:Lease){
 discard_staged(&mut l);
 free(l.updates);
 with_registry(|r|{let p=&mut r.pairs[l.resource];assert!(p.state==State::Live&&p.claim.resource_cookie==l.generation&&p.references!=0&&p.mapping_references!=0);p.references-=1;p.mapping_references-=1;
  if let Some((i,g))=l.heap{let h=&mut r.pairs[i];assert!(h.claim.heap_cookie==g&&h.references!=0);h.references-=1;}
  if let Some((i,g,_,_,_))=l.source&&i!=l.resource{let p=&mut r.pairs[i];assert!(p.claim.resource_cookie==g&&p.references!=0&&p.mapping_references!=0);p.references-=1;p.mapping_references-=1;}
 });
}
/// Exact mapped and prospective physical owners,including accepted uncertainty.
pub(super) unsafe fn pair_names_locked(p:Pair,allocation:u32,offset:u64,bytes:u64)->bool{
 if p.sparse==0||allocation==0||bytes==0{return false;}let m=unsafe{mapping(p.sparse)};let r=unsafe{&*REGISTRY.0.get()};
 let first=(offset/HEAP_ALIGNMENT)as usize;let end=offset.saturating_add(bytes).div_ceil(HEAP_ALIGNMENT).min(m.tiles as u64)as usize;
 for table in [m.current,m.prospective]{if table==0{continue;}for i in first..end{let t=unsafe{tile(table,i)};if t.heap!=NONE{let h=r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);if unsafe{ql_dx12_wddm_image_allocation(h.wddm_owner)}==allocation{return true;}}}}
 false
}
pub(super) unsafe fn names_locked(l:&Lease,allocation:u32)->bool{
 if allocation==0{return false;}let r=unsafe{&*REGISTRY.0.get()};let p=r.pairs[l.resource];
 if l.published{return unsafe{pair_names_locked(p,allocation,0,p.heap_bytes)};}
 for i in 0..(p.heap_bytes/HEAP_ALIGNMENT)as usize{
  let mut t=match unsafe{current_tile(r,p,i)}{Ok(t)=>t,Err(_)=>return true};
  if let Some((source,_,first,destination,n))=l.source{
   if i>=destination as usize&&i<(destination+n)as usize{t=match unsafe{current_tile(r,r.pairs[source],first as usize+i-destination as usize)}{Ok(t)=>t,Err(_)=>return true};}
  }else{for j in 0..l.count{let u=unsafe{update(l,j)};if i<u.tile as usize||i>=(u.tile+u.count)as usize||u.flags==2{continue;}t=if u.flags==1{Tile::NULL}else{let Some((h,g))=l.heap else{return true};Tile{heap:h,generation:g,offset:(u.heap_tile+if u.flags==4{0}else{(i-u.tile as usize)as u64})*HEAP_ALIGNMENT}};}}
  if t.heap!=NONE{let h=r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);if unsafe{ql_dx12_wddm_image_allocation(h.wddm_owner)}==allocation{return true;}}
 }
 false
}
pub(super) unsafe fn available_locked(p:&Pair,offset:u64,bytes:u64)->Result<(),i32>{
 if p.sparse==0{return Ok(());}let m=unsafe{mapping(p.sparse)};let r=unsafe{&*REGISTRY.0.get()};
 let end=offset.checked_add(bytes).ok_or(E_INVALIDARG)?;if end>(m.tiles as u64)*HEAP_ALIGNMENT{return Err(E_INVALIDARG);}
 for i in (offset/HEAP_ALIGNMENT)as usize..end.div_ceil(HEAP_ALIGNMENT)as usize{let t=unsafe{tile(m.current,i)};if t.heap!=NONE{let h=r.pairs[t.heap];assert!(h.state==State::Live&&h.claim.heap_cookie==t.generation&&h.references!=0);if h.operating||h.offered{return Err(BUSY);}}}Ok(())
}
pub(super) fn drain(p:&Pair)->i32{
 let m=unsafe{mapping(p.sparse)};if m.target==0&&!m.uncertain{return 0;}
 let mut result=TransferResult::default();let status=unsafe{ql_dx12_native_transfer_drain(p.claim.adapter,&mut result)};
 if result.drain_complete==1{0}else if status<0{status}else{BUSY}
}
pub(super) fn destroy(p:&Pair)->i32{
 let m=unsafe{mapping(p.sparse)};let status=unsafe{ql_dx12_native_buffer_destroy(p.claim.adapter,m.token)};if status<0{return status;}
 drop_tiles(m.current,m.tiles);drop_tiles(m.prospective,m.tiles);free(p.sparse);0
}

pub(super) fn token_matches_locked(p:Pair,token:u64)->bool{p.token==token||(p.sparse!=0&&unsafe{mapping(p.sparse).token==token})}
pub(super) fn active(device:usize,cookie:u64,resource:usize,generation:u64)->bool{
 with_registry(|r|r.pairs.iter().any(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation&&p.sparse!=0))
}
pub(super) fn retain_whole(device:usize,cookie:u64,resource:usize,generation:u64,heap:usize,heap_cookie:u64,offset:u64,tiles:u32)->Result<PlacementLease,i32>{
 let whole=with_registry(|r|r.pairs.iter().find(|p|p.state==State::Live&&p.device==device&&p.device_cookie==cookie&&p.resource==resource&&p.claim.resource_cookie==generation).map(|p|(p.heap_bytes/HEAP_ALIGNMENT)as u32)).ok_or(E_INVALIDARG)?;
 if offset%HEAP_ALIGNMENT!=0||(tiles!=0&&tiles!=whole){return Err(E_INVALIDARG);}
 let update=Update{tile:0,count:whole,flags:if heap==0{1}else{0},reserved:0,heap_tile:offset/HEAP_ALIGNMENT};
 unsafe{retain_update(device,cookie,resource,generation,heap,heap_cookie,1,&update)}
}
