//! Self-contained native PSO blobs: logical roots, complete shader components,
//! normalized state and actual Vulkan cache data. No process key is serialized.
use super::{Kind,State,recipe};
use crate::{native_objects as objects,native_shaders as shaders};
use core::{cell::UnsafeCell,mem,slice};
const INVALID:i32=0x8007_0057u32 as i32;
const NO_MEMORY:i32=0x8007_000eu32 as i32;
const DRIVER:i32=0x887e_0002u32 as i32;
const ADAPTER:i32=0x887e_0001u32 as i32;
const MAGIC:u32=0x3142_5051;
// Bump on incompatible native reconstruction semantics, independently of the
// individual root,shader,logical-metadata and recipe frame versions.
const COMPATIBILITY:u32=1;
const HEADER:usize=160;
const fn build_id()->[u32;8]{let mut out=[0u32;8];if let Some(text)=option_env!("QLDX12_PIPELINE_BUILD_ID"){let bytes=text.as_bytes();assert!(bytes.len()==64);let mut i=0;while i<64{let digit=match bytes[i]{b'0'..=b'9'=>bytes[i]-b'0',b'a'..=b'f'=>bytes[i]-b'a'+10,_=>panic!("invalid pipeline build digest")};out[i/8]=(out[i/8]<<4)|digit as u32;i+=1;}}out}
const BUILD_ID:[u32;8]=build_id();
unsafe extern "C"{
 fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
 fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
 fn ql_dx12_native_pipeline_identity(adapter:usize,identity:*mut u32)->i32;
 fn ql_dx12_vk_compute_shader_data(owner:usize,bytes:*mut usize,data:*mut u8)->i32;
 fn ql_dx12_vk_graphics_shader_data(owner:usize,stage:u32,bytes:*mut usize,data:*mut u8)->i32;
 fn ql_dx12_vk_compute_pipeline_cache_data(owner:usize,bytes:*mut usize,data:*mut u8)->i32;
 fn ql_dx12_vk_graphics_pipeline_cache_data(owner:usize,bytes:*mut usize,data:*mut u8)->i32;
}
pub struct HiddenRoot{storage:usize,cookie:u64}
impl HiddenRoot{pub fn release(self,device:usize,dc:u64){let status=shaders::ql_dx12_native_root_retire(device,dc,self.storage,self.cookie);assert!(status>=0,"hidden root retires after its final native pipeline lease");unsafe{ql_dx12_native_recording_free(self.storage as *mut core::ffi::c_void)};}}
struct DeviceHold(Option<objects::DeviceQueryLease>);impl Drop for DeviceHold{fn drop(&mut self){if let Some(lease)=self.0.take(){objects::release_device_query(lease);}}}
struct Allocation(*mut u8);impl Drop for Allocation{fn drop(&mut self){if !self.0.is_null(){unsafe{ql_dx12_native_recording_free(self.0.cast())};}}}
struct Pin{index:usize,cookie:u64,adapter:usize,owner:usize,kind:Kind,recipe:recipe::Recipe,flags:u32,plan:shaders::RootPlan,wide:shaders::wide_roots::Owned}
impl Pin{
 fn acquire(device:usize,dc:u64,storage:usize,cookie:u64)->Result<Self,i32>{super::with_registry(|r|{let index=r.iter().position(|p|p.state==State::Live && p.device==device && p.device_cookie==dc && p.storage==storage && p.cookie==cookie).ok_or(INVALID)?;let p=&mut r[index];p.references=p.references.checked_add(1).ok_or(super::BUSY)?;let (flags,plan,wide)=p.root.as_ref().expect("live native PSO retains its root").cache_parts();Ok(Self{index,cookie,adapter:p.adapter,owner:p.owner,kind:p.kind,recipe:p.recipe,flags,plan,wide})})}
 fn definition(&self)->shaders::root_cache::Definition<'_>{if self.wide.address==0{shaders::root_cache::Definition::Legacy(&self.plan)}else{shaders::root_cache::Definition::Wide{roots:self.wide.root_count,entries:self.wide.entries()}}}
 unsafe fn shader(&self,stage:usize,bytes:*mut usize,data:*mut u8)->i32{if self.kind==Kind::Compute{unsafe{ql_dx12_vk_compute_shader_data(self.owner,bytes,data)}}else{unsafe{ql_dx12_vk_graphics_shader_data(self.owner,stage as u32,bytes,data)}}}
 unsafe fn cache(&self,bytes:*mut usize,data:*mut u8)->i32{if self.kind==Kind::Compute{unsafe{ql_dx12_vk_compute_pipeline_cache_data(self.owner,bytes,data)}}else{unsafe{ql_dx12_vk_graphics_pipeline_cache_data(self.owner,bytes,data)}}}
}
impl Drop for Pin{fn drop(&mut self){super::with_registry(|r|{let p=&mut r[self.index];assert!(p.state==State::Live && p.cookie==self.cookie && p.references!=0);p.references-=1;});}}
fn word(bytes:&[u8],index:usize)->u32{u32::from_le_bytes(bytes[index*4..index*4+4].try_into().unwrap())}
fn put(bytes:&mut[u8],index:usize,value:u32){bytes[index*4..index*4+4].copy_from_slice(&value.to_le_bytes());}
fn checksum(bytes:&[u8],skip:usize)->u32{let mut hash=0x811c9dc5u32;for(i,&v)in bytes.iter().enumerate(){if !(skip..skip+4).contains(&i){hash=(hash^u32::from(v)).wrapping_mul(0x01000193);}}hash}
fn align(bytes:usize)->Option<usize>{bytes.checked_add(3).map(|n|n&!3)}
fn total(lengths:&[usize;9])->Option<usize>{lengths[..8].iter().try_fold(HEADER,|n,v|n.checked_add(*v))?.checked_add(align(lengths[8])?).filter(|n|u32::try_from(*n).is_ok())}
pub struct View<'a>{pub identity:[u32;8],pub recipe:recipe::Recipe,pub root:&'a[u8],pub stages:[&'a[u8];6],pub cache:&'a[u8]}
impl<'a> View<'a>{
 pub fn parse(bytes:&'a[u8])->Result<Self,i32>{
  if bytes.len()<HEADER || bytes.len()%4!=0 || word(bytes,0)!=MAGIC || word(bytes,1)!=1 || word(bytes,2) as usize!=bytes.len(){return Err(INVALID);}
  if word(bytes,3)!=COMPATIBILITY || [word(bytes,22),word(bytes,23),word(bytes,24),word(bytes,25)]!=[1,1,2,1]{return Err(DRIVER);}
  if (26..34).any(|i|word(bytes,i)!=BUILD_ID[i-26]){return Err(DRIVER);}
  if (34..39).any(|i|word(bytes,i)!=0) || word(bytes,39)!=checksum(bytes,156){return Err(INVALID);}
  let lengths=core::array::from_fn(|i|word(bytes,12+i) as usize);if total(&lengths)!=Some(bytes.len()) || lengths[0]!=recipe::BYTES || lengths[1]<32 || lengths[8]<32{return Err(INVALID);}
  let mut at=HEADER;let recipe=recipe::Recipe::decode(&bytes[at..at+lengths[0]])?;at+=lengths[0];if recipe.stages!=word(bytes,21){return Err(INVALID);}
  let root=&bytes[at..at+lengths[1]];at+=lengths[1];let rv=shaders::root_cache::View::parse(root)?;if rv.kind==0{rv.legacy()?;}
  let mut stages:[&[u8];6]=[&[];6];for i in 0..6{let length=lengths[i+2];if (length!=0)!=(recipe.stages&(1<<i)!=0){return Err(INVALID);}if length!=0{let stage=&bytes[at..at+length];validate_stage(stage,i)?;stages[i]=stage;}at+=length;}
  let cache=&bytes[at..at+lengths[8]];if bytes[at+lengths[8]..].iter().any(|v|*v!=0){return Err(INVALID);}
  let identity=core::array::from_fn(|i|word(bytes,4+i));if word(cache,0)<32 || word(cache,0) as usize>cache.len() || word(cache,1)!=1 || word(cache,2)!=identity[0] || word(cache,3)!=identity[1] || (0..4).any(|i|word(cache,4+i)!=identity[4+i]){return Err(INVALID);}
  Ok(Self{identity,recipe,root,stages,cache})
 }
 fn compatible(&self,identity:[u32;8])->Result<(),i32>{if self.identity[..2]!=identity[..2]{Err(ADAPTER)}else if self.identity!=identity{Err(DRIVER)}else{Ok(())}}
}
fn validate_stage(bytes:&[u8],stage:usize)->Result<(),i32>{
 const META:usize=13+6*crate::shader_native_contract::DESCRIPTOR_WINDOW_COUNT;
 const CODE:usize=(8+META)*4;
 if bytes.len()<CODE+20 || bytes.len()%4!=0 || word(bytes,0)!=0x3143_5351 || word(bytes,1)!=crate::shader_native_contract::COMPILED_CACHE_VERSION || word(bytes,2) as usize!=bytes.len() || word(bytes,4) as usize!=stage || word(bytes,5) as usize!=META || word(bytes,7)!=checksum(bytes,28){return Err(INVALID);}
 let code=word(bytes,3) as usize;let native=word(bytes,6) as usize;if code<20 || code>crate::shader_contract::MAX_OUTPUT || code%4!=0 || native==0 || CODE.checked_add(code).and_then(|n|n.checked_add(native))!=Some(bytes.len()){return Err(INVALID);}
 let metadata=shaders::shader_cache::Metadata::decode(&bytes[CODE+code..])?;let expected=[shaders::STAGE_VERTEX,shaders::STAGE_HULL,shaders::STAGE_DOMAIN,shaders::STAGE_GEOMETRY,shaders::STAGE_PIXEL,shaders::STAGE_COMPUTE][stage];if metadata.stage!=expected{return Err(INVALID);}Ok(())
}
fn identity(adapter:usize)->Result<[u32;8],i32>{let mut result=[0;8];let status=unsafe{ql_dx12_native_pipeline_identity(adapter,result.as_mut_ptr())};if status<0{Err(status)}else{Ok(result)}}

// Only the CPU allocation is retained after serialization;it owns no selected
// device,Vulkan owner or pending work. Device teardown collects abandoned data.
struct Serialized{next:usize,device:usize,dc:u64,bytes:usize}
struct Head(UnsafeCell<usize>);unsafe impl Sync for Head{}static HEAD:Head=Head(UnsafeCell::new(0));
fn register(node:*mut Serialized){super::with_registry(|_|unsafe{(*node).next=*HEAD.0.get();*HEAD.0.get()=node as usize;});}
fn take(device:usize,dc:u64,data:usize,bytes:usize,all:bool)->Option<usize>{super::with_registry(|_|unsafe{let mut link=HEAD.0.get();while *link!=0{let node=*link as *mut Serialized;let address=node.add(1) as usize;if (*node).device==device && (*node).dc==dc && (all || (address==data && (*node).bytes==bytes)){*link=(*node).next;return Some(node as usize);}link=&raw mut (*node).next;}None})}
#[unsafe(no_mangle)]pub extern "C" fn ql_dx12_native_pipeline_blob_collect(device:usize,dc:u64){while let Some(node)=take(device,dc,0,0,true){unsafe{ql_dx12_native_recording_free(node as *mut core::ffi::c_void)};}}
#[unsafe(no_mangle)]pub extern "C" fn ql_dx12_native_pipeline_blob_destroy(device:usize,dc:u64,data:usize,bytes:usize)->i32{match take(device,dc,data,bytes,false){Some(node)=>{unsafe{ql_dx12_native_recording_free(node as *mut core::ffi::c_void)};0},None=>INVALID}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pipeline_blob_export(device:usize,dc:u64,storage:usize,cookie:u64,out:*mut *const u8,size:*mut usize)->i32{
 if out.is_null() || size.is_null(){return INVALID;}
 let lease=match objects::retain_device_query(device,dc){Ok(lease)=>lease,Err(status)=>return status};let _hold=DeviceHold(Some(lease));
 let pin=match Pin::acquire(device,dc,storage,cookie){Ok(pin)=>pin,Err(status)=>return status};
 let result=(||->Result<(),i32>{let identity=identity(pin.adapter)?;let mut lengths=[0usize;9];lengths[0]=recipe::BYTES;lengths[1]=pin.definition().byte_len()?;
  for i in 0..6{if pin.recipe.stages&(1<<i)!=0{let status=unsafe{pin.shader(i,&mut lengths[i+2],core::ptr::null_mut())};if status<0{return Err(status);}}}
  let status=unsafe{pin.cache(&mut lengths[8],core::ptr::null_mut())};if status<0{return Err(status);}let bytes=total(&lengths).ok_or(NO_MEMORY)?;let allocation=bytes.checked_add(mem::size_of::<Serialized>()).ok_or(NO_MEMORY)?;
  let mut memory=Allocation(unsafe{ql_dx12_native_recording_allocate(allocation)}.cast());if memory.0.is_null(){return Err(NO_MEMORY);}let node=memory.0.cast::<Serialized>();let data=unsafe{node.add(1)}.cast::<u8>();let blob=unsafe{slice::from_raw_parts_mut(data,bytes)};blob.fill(0);
  for(i,v)in [MAGIC,1,bytes as u32,COMPATIBILITY].into_iter().enumerate(){put(blob,i,v);}for(i,v)in identity.into_iter().enumerate(){put(blob,4+i,v);}for(i,&v)in lengths.iter().enumerate(){put(blob,12+i,u32::try_from(v).map_err(|_|NO_MEMORY)?);}put(blob,21,pin.recipe.stages);for(i,v)in [1,1,2,1].into_iter().enumerate(){put(blob,22+i,v);}for(i,v)in BUILD_ID.into_iter().enumerate(){put(blob,26+i,v);}
  let mut at=HEADER;pin.recipe.encode(&mut blob[at..at+lengths[0]])?;at+=lengths[0];pin.definition().encode(pin.flags,&mut blob[at..at+lengths[1]])?;at+=lengths[1];
  for i in 0..6{let length=lengths[i+2];if length!=0{let mut copied=length;let status=unsafe{pin.shader(i,&mut copied,data.add(at))};if status<0{return Err(status);}if copied!=length{return Err(INVALID);}}at+=length;}
  let mut copied=lengths[8];let status=unsafe{pin.cache(&mut copied,data.add(at))};if status<0{return Err(status);}if copied!=lengths[8]{return Err(INVALID);}let hash=checksum(blob,156);put(blob,39,hash);View::parse(blob)?;
  unsafe{node.write(Serialized{next:0,device,dc,bytes})};register(node);memory.0=core::ptr::null_mut();unsafe{out.write(data);size.write(bytes)};Ok(())})();result.err().unwrap_or(0)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pipeline_blob_size(device:usize,dc:u64,data:*const u8,bytes:usize)->usize{
 if data.is_null() || bytes>isize::MAX as usize{return 0;}let view=match View::parse(unsafe{slice::from_raw_parts(data,bytes)}){Ok(view)=>view,Err(_)=>return 0};let lease=match objects::retain_device_query(device,dc){Ok(lease)=>lease,Err(_)=>return 0};let status=identity(lease.adapter()).and_then(|id|view.compatible(id));objects::release_device_query(lease);if status.is_ok(){objects::STORAGE_BYTES}else{0}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pipeline_blob_import(device:usize,dc:u64,storage:usize,data:*const u8,bytes:usize,output:*mut u64)->i32{
 if data.is_null() || output.is_null() || bytes>isize::MAX as usize{return INVALID;}
 let view=match View::parse(unsafe{slice::from_raw_parts(data,bytes)}){Ok(view)=>view,Err(status)=>return status};let lease=match objects::retain_device_query(device,dc){Ok(lease)=>lease,Err(status)=>return status};let adapter=lease.adapter();let _hold=DeviceHold(Some(lease));if let Err(status)=identity(adapter).and_then(|id|view.compatible(id)){return status;}
 let memory=unsafe{ql_dx12_native_recording_allocate(objects::STORAGE_BYTES)}.cast::<u64>();if memory.is_null(){return NO_MEMORY;}unsafe{memory.write(0)};let mut root_cookie=0;
 let status=unsafe{shaders::root_cache::ql_dx12_native_root_cache_restore(device,dc,memory as usize,view.root.as_ptr(),view.root.len(),&mut root_cookie)};
 if status<0{unsafe{ql_dx12_native_recording_free(memory.cast())};return status;}
 let root=HiddenRoot{storage:memory as usize,cookie:root_cookie};let mut stage_storage=[0u64;6];let mut stage_cookies=[0u64;6];let mut keys=[0usize;6];let mut status=0;
 for i in 0..6{if view.recipe.stages&(1<<i)!=0{keys[i]=stage_storage.as_mut_ptr().wrapping_add(i) as usize;status=unsafe{shaders::shader_cache::ql_dx12_native_shader_cache_restore(device,dc,root.storage,root.cookie,keys[i],view.stages[i].as_ptr(),view.stages[i].len(),&mut stage_cookies[i])};if status<0{break;}}}
 let mut cookie=0;if status>=0{status=unsafe{recipe::restore(device,dc,root.storage,root.cookie,storage,data.add(HEADER),recipe::BYTES,keys.as_ptr(),stage_cookies.as_ptr(),&mut cookie,Some(view.cache))};}
 for i in (0..6).rev(){if stage_cookies[i]!=0{let result=shaders::ql_dx12_native_shader_retire(device,dc,keys[i],stage_cookies[i]);assert!(result>=0,"completed native PSO reconstruction releases each temporary shader");}}
 if status<0{root.release(device,dc);return status;}
 super::with_registry(|r|{let p=r.iter_mut().find(|p|p.state==State::Live && p.device==device && p.device_cookie==dc && p.storage==storage && p.cookie==cookie).expect("freshly reconstructed native PSO");p.hidden_root=Some(root);});unsafe{output.write(cookie)};0
}

#[cfg(test)]mod tests{
 use super::*;
 #[test]fn blob_lengths_are_checked_and_cache_padding_is_explicit(){assert_eq!(total(&[908,32,0,0,0,0,0,0,33]),Some(1136));assert!(total(&[usize::MAX;9]).is_none());assert!(total(&[u32::MAX as usize;9]).is_none());}
 #[test]fn blob_header_corruption_and_version_mismatch_are_distinct(){let mut bytes=vec![0;HEADER];for(i,v)in [MAGIC,1,HEADER as u32,COMPATIBILITY].into_iter().enumerate(){put(&mut bytes,i,v);}assert!(matches!(View::parse(&bytes),Err(DRIVER)));for(i,v)in [1,1,2,1].into_iter().enumerate(){put(&mut bytes,22+i,v);}assert!(matches!(View::parse(&bytes),Err(INVALID)));put(&mut bytes,3,COMPATIBILITY+1);assert!(matches!(View::parse(&bytes),Err(DRIVER)));}
 #[test]fn cache_identity_rejects_other_adapters_and_driver_generations(){let view=View{identity:[1,2,3,4,5,6,7,8],recipe:recipe::Recipe::compute(0),root:&[],stages:[&[];6],cache:&[]};assert!(view.compatible(view.identity).is_ok());let mut changed=view.identity;changed[0]+=1;assert_eq!(view.compatible(changed),Err(ADAPTER));let mut changed=view.identity;changed[2]+=1;assert_eq!(view.compatible(changed),Err(DRIVER));}
}
