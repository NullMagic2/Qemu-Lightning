//! Logical native shader state, with no registry keys, pointers or GPU handles.
//! Projection ownership is rebuilt from the supplied logical root and checked
//! against this exact physical plan before a restored shader can be published.
use super::{RootPlan,root_cache,Shader};
use crate::shader_native_contract::{NativeIoRequirements,NativeSignature,NativeSrvLayouts,NativeSrvLayout,NativeSamplerModes};
const INVALID:i32=0x8007_0057u32 as i32;
const MORE_DATA:i32=0x887a_0003u32 as i32;
const NO_MEMORY:i32=0x8007_000eu32 as i32;
const MAGIC:u32=0x314d_4c51;
// NativeIoRequirements contains only normalized32-bit fields. Derive its
// serialized extent from the paired schema instead of an old fixed patch count.
const IO_WORDS:usize=core::mem::size_of::<NativeIoRequirements>()/4;
const LAYOUT_WORDS:usize=6+128+crate::shader_native_contract::SRV_LAYOUT_LIMIT*6;
const WORDS:usize=3+32+IO_WORDS+64*3+LAYOUT_WORDS+132+12;
const PREFIX:usize=32+WORDS*4;
unsafe extern "C"{
 fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
 fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
 fn ql_dx12_vk_shader_set_native_metadata(owner:usize,data:*const u8,bytes:usize)->i32;
 fn ql_dx12_vk_shader_cache_data(owner:usize,bytes:*mut usize,data:*mut u8)->i32;
 fn ql_dx12_shader_cache_native_data(data:*const u8,bytes:usize,output:*mut *const u8,native_bytes:*mut usize)->i32;
}
#[derive(Clone,Copy)]
pub struct Metadata<'a> {
 pub projection:Option<super::root_projection::Projection<'a>>,
 pub plan:RootPlan,pub stage:u32,pub stream_output:bool,pub discard:bool,
 pub vertex_inputs:[u32;32],pub io:NativeIoRequirements,
 pub resource_bytes:[u32;64],pub strides:[u16;64],pub formats:[u16;64],
 pub srv_layouts:NativeSrvLayouts,pub sampler_elements:NativeSamplerModes,pub sampled:[u64;6],
}
impl<'a> Metadata<'a> {
 pub(super) fn from_shader(shader:&Shader,plan:RootPlan,stream_output:bool,projection:Option<super::root_projection::Projection<'a>>)->Self{Self{projection,plan,stage:shader.stage,stream_output,discard:shader.stream_output_discard,vertex_inputs:shader.vertex_inputs,io:shader.io,resource_bytes:shader.resource_bytes,strides:shader.buffer_strides,formats:shader.buffer_formats,srv_layouts:shader.srv_layouts,sampler_elements:shader.sampler_elements,sampled:shader.sampled}}
 pub fn byte_len(&self)->Result<usize,i32>{root_cache::Definition::Legacy(&self.plan).byte_len()?.checked_add(PREFIX).and_then(|n|self.projection.map_or(Some(n),|p|p.len().checked_mul(super::root_projection::Projection::RECORD_BYTES).and_then(|k|n.checked_add(k)))).filter(|&n|u32::try_from(n).is_ok()).ok_or(NO_MEMORY)}
 pub fn encode(&self,out:&mut[u8])->Result<usize,i32>{
  let needed=self.byte_len()?;if out.len()<needed{return Err(MORE_DATA);}
  if !self.valid(){return Err(INVALID);}
  let out=&mut out[..needed];let root_bytes=root_cache::Definition::Legacy(&self.plan).byte_len()?;
  for (i,value) in [MAGIC,2,needed as u32,root_bytes as u32,WORDS as u32,self.projection.is_some()as u32,self.projection.map_or(0,|p|p.len()as u32),0].into_iter().enumerate(){put(out,i,value);}
  let mut w=Writer{bytes:&mut out[32..PREFIX],at:0};w.word(self.stage);w.word(self.stream_output as u32);w.word(self.discard as u32);
  w.words(&self.vertex_inputs);w.word(self.io.version);w.word(self.io.bytes);w.words(&self.io.resource_bytes);w.words(&self.io.inputs);w.words(&self.io.outputs);w.word(self.io.patch_count);
  for p in &self.io.patches{w.words(&[p.system_value,p.register,p.mask,p.component_type,p.minimum_precision]);}w.words(&self.io.tessellation);
  w.words(&self.resource_bytes);for v in self.strides{w.word(u32::from(v));}for v in self.formats{w.word(u32::from(v));}
  let l=&self.srv_layouts;w.words(&[l.version,l.bytes,l.count,l.reserved]);w.long(l.mixed);for v in l.strides{w.word(u32::from(v));}for v in l.formats{w.word(u32::from(v));}
  for r in &l.ranges{w.words(&[u32::from(r.binding),u32::from(r.first),u32::from(r.count),u32::from(r.format),u32::from(r.stride),u32::from(r.reserved)]);}
  let s=&self.sampler_elements;w.words(&[s.version,s.bytes,s.reserved[0],s.reserved[1]]);for v in s.ordinary{w.word(u32::from(v));}for v in s.comparison{w.word(u32::from(v));}for v in self.sampled{w.long(v);}
  debug_assert_eq!(w.at,WORDS);root_cache::Definition::Legacy(&self.plan).encode(0,&mut out[PREFIX..PREFIX+root_bytes])?;if let Some(p)=self.projection{p.encode(&mut out[PREFIX+root_bytes..])?;}let hash=checksum(out);put(out,7,hash);Ok(needed)
 }
 pub fn decode(bytes:&'a[u8])->Result<Self,i32>{
  if bytes.len()<PREFIX+32 || bytes.len()%4!=0 || word(bytes,0)!=MAGIC || word(bytes,1)!=2 || word(bytes,2) as usize!=bytes.len() || word(bytes,4)!=WORDS as u32 || word(bytes,5)>1 || (word(bytes,5)==0 && word(bytes,6)!=0) || word(bytes,7)!=checksum(bytes){return Err(INVALID);}
  let root_end=PREFIX.checked_add(word(bytes,3)as usize).ok_or(INVALID)?;let projection_bytes=(word(bytes,6)as usize).checked_mul(super::root_projection::Projection::RECORD_BYTES).ok_or(INVALID)?;
  if root_end.checked_add(projection_bytes)!=Some(bytes.len()){return Err(INVALID);}
  let projection=if word(bytes,5)!=0{if projection_bytes==0{return Err(INVALID);}Some(super::root_projection::Projection::Encoded(&bytes[root_end..]))}else{None};
  let root=root_cache::View::parse(&bytes[PREFIX..root_end])?;if root.flags!=0{return Err(INVALID);}let plan=root.legacy()?;
  let mut r=Reader{bytes:&bytes[32..PREFIX],at:0};let stage=r.word();let stream_output=r.flag()?;let discard=r.flag()?;let vertex_inputs=r.words();
  let mut io=NativeIoRequirements{version:r.word(),bytes:r.word(),resource_bytes:r.words(),inputs:r.words(),outputs:r.words(),patch_count:r.word(),..NativeIoRequirements::default()};
  for p in &mut io.patches{*p=NativeSignature{system_value:r.word(),register:r.word(),mask:r.word(),component_type:r.word(),minimum_precision:r.word()};}io.tessellation=r.words();
  let resource_bytes=r.words();let strides=r.shorts()?;let formats=r.shorts()?;
  let mut srv_layouts=NativeSrvLayouts{version:r.word(),bytes:r.word(),count:r.word(),reserved:r.word(),mixed:r.long(),strides:r.shorts()?,formats:r.shorts()?,..NativeSrvLayouts::EMPTY};
  for e in &mut srv_layouts.ranges{*e=NativeSrvLayout{binding:r.byte()?,first:r.byte()?,count:r.byte()?,format:r.byte()?,stride:r.short()?,reserved:r.short()?};}
  let sampler_elements=NativeSamplerModes{version:r.word(),bytes:r.word(),reserved:r.words(),ordinary:r.shorts()?,comparison:r.shorts()?};let mut sampled=[0;6];for v in &mut sampled{*v=r.long();}debug_assert_eq!(r.at,WORDS);
  let out=Self{projection,plan,stage,stream_output,discard,vertex_inputs,io,resource_bytes,strides,formats,srv_layouts,sampler_elements,sampled};if !out.valid(){return Err(INVALID);}Ok(out)
 }
 fn valid(&self)->bool{
  matches!(self.stage,super::STAGE_VERTEX|super::STAGE_PIXEL|super::STAGE_COMPUTE|super::STAGE_GEOMETRY|super::STAGE_HULL|super::STAGE_DOMAIN) && self.plan.valid() && self.srv_layouts.valid() && self.sampler_elements.valid() && super::valid_stage_io(self.stage,&self.io,&self.resource_bytes) && (!self.stream_output || self.stage==super::STAGE_GEOMETRY) && (!self.discard || self.stream_output)
 }
 pub fn attach(&self,owner:usize)->i32{
  let bytes=match self.byte_len(){Ok(bytes)=>bytes,Err(status)=>return status};let memory=unsafe{ql_dx12_native_recording_allocate(bytes)}.cast::<u8>();if memory.is_null(){return NO_MEMORY;}
  let encoded=self.encode(unsafe{core::slice::from_raw_parts_mut(memory,bytes)});let status=match encoded{Ok(_)=>unsafe{ql_dx12_vk_shader_set_native_metadata(owner,memory,bytes)},Err(status)=>status};unsafe{ql_dx12_native_recording_free(memory.cast())};status
 }
}
fn word(bytes:&[u8],at:usize)->u32{u32::from_le_bytes(bytes[at*4..at*4+4].try_into().unwrap())}
fn put(bytes:&mut[u8],at:usize,value:u32){bytes[at*4..at*4+4].copy_from_slice(&value.to_le_bytes());}
fn checksum(bytes:&[u8])->u32{let mut hash=0x811c9dc5u32;for (i,&v) in bytes.iter().enumerate(){if !(28..32).contains(&i){hash=(hash^u32::from(v)).wrapping_mul(0x01000193);}}hash}
struct Writer<'a>{bytes:&'a mut[u8],at:usize}
impl Writer<'_>{fn word(&mut self,v:u32){put(self.bytes,self.at,v);self.at+=1;}fn words(&mut self,v:&[u32]){for &v in v{self.word(v);}}fn long(&mut self,v:u64){self.word(v as u32);self.word((v>>32) as u32);}}
struct Reader<'a>{bytes:&'a[u8],at:usize}
impl Reader<'_>{fn word(&mut self)->u32{let v=word(self.bytes,self.at);self.at+=1;v}fn words<const N:usize>(&mut self)->[u32;N]{core::array::from_fn(|_|self.word())}fn short(&mut self)->Result<u16,i32>{u16::try_from(self.word()).map_err(|_|INVALID)}fn byte(&mut self)->Result<u8,i32>{u8::try_from(self.word()).map_err(|_|INVALID)}fn shorts<const N:usize>(&mut self)->Result<[u16;N],i32>{let mut out=[0;N];for v in &mut out{*v=self.short()?;}Ok(out)}fn long(&mut self)->u64{u64::from(self.word())|(u64::from(self.word())<<32)}fn flag(&mut self)->Result<bool,i32>{match self.word(){0=>Ok(false),1=>Ok(true),_=>Err(INVALID)}}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_cache_write(device:usize,device_cookie:u64,storage:usize,cookie:u64,output:*mut u8,bytes:*mut usize)->i32{
 if bytes.is_null(){return INVALID;}
 let lease=super::with_registry(|r|{let index=r.shaders.iter().position(|s|s.state==super::State::Live && s.device==device && s.device_cookie==device_cookie && s.storage==storage && s.cookie==cookie).ok_or(INVALID)?;r.shaders[index].references=r.shaders[index].references.checked_add(1).ok_or(super::BUSY)?;Ok((index,r.shaders[index].owner))});
 let (index,owner)=match lease{Ok(value)=>value,Err(status)=>return status};let status=unsafe{ql_dx12_vk_shader_cache_data(owner,bytes,output)};super::with_registry(|r|r.shaders[index].references-=1);status
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_cache_restore(device:usize,device_cookie:u64,root:usize,root_cookie:u64,storage:usize,input:*const u8,bytes:usize,cookie:*mut u64)->i32{
 if input.is_null() || cookie.is_null() || bytes>isize::MAX as usize{return INVALID;}
 let mut metadata=core::ptr::null();let mut length=0;let status=unsafe{ql_dx12_shader_cache_native_data(input,bytes,&mut metadata,&mut length)};if status<0{return status;}
 let metadata=match Metadata::decode(unsafe{core::slice::from_raw_parts(metadata,length)}){Ok(value)=>value,Err(status)=>return status};
 unsafe{super::create_shader_impl(device,device_cookie,root,root_cookie,storage,metadata.stage,0,metadata.vertex_inputs.as_ptr(),cookie,None,Some((&metadata,input,bytes)))}
}

#[cfg(test)]mod tests{
 use super::*;
 fn base()->Metadata<'static>{let shader=Shader::vacant();let mut value=Metadata::from_shader(&shader,RootPlan::empty(),false,None);value.stage=super::super::STAGE_COMPUTE;value}
 #[test]fn logical_metadata_roundtrip_preserves_all_numeric_fields(){let mut value=base();value.resource_bytes[0]=65536;value.strides[63]=2048;value.formats[60]=43;value.sampled=[1,2,4,8,16,24];value.sampler_elements.ordinary[3]=0x5555;value.sampler_elements.comparison[3]=0xaaaa;value.srv_layouts.version=crate::shader_native_contract::RESOURCE_LAYOUT_VERSION;value.srv_layouts.count=1;value.srv_layouts.ranges[0]=NativeSrvLayout{binding:65,first:70,count:58,format:42,..NativeSrvLayout::EMPTY};let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();let restored=Metadata::decode(&bytes).unwrap();assert_eq!(restored.resource_bytes,value.resource_bytes);assert_eq!(restored.strides,value.strides);assert_eq!(restored.formats,value.formats);assert_eq!(restored.srv_layouts.ranges,value.srv_layouts.ranges);assert_eq!(restored.sampler_elements,value.sampler_elements);assert_eq!(restored.sampled,value.sampled);let mut again=vec![0;bytes.len()];restored.encode(&mut again).unwrap();assert_eq!(bytes,again);}
 #[test]fn texel_namespace_and_mixed_classes_survive_cache_roundtrip(){
  let mut value=base();value.srv_layouts.version=crate::shader_native_contract::RESOURCE_LAYOUT_VERSION;value.srv_layouts.count=2;value.srv_layouts.mixed=1u64<<63;
  value.srv_layouts.ranges[0]=NativeSrvLayout{binding:255,first:0,count:64,format:41,reserved:crate::shader_native_contract::SRV_LAYOUT_TEXEL,..NativeSrvLayout::EMPTY};
  value.srv_layouts.ranges[1]=NativeSrvLayout{binding:255,first:64,count:64,format:43,reserved:crate::shader_native_contract::SRV_LAYOUT_TEXEL,..NativeSrvLayout::EMPTY};
  let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();let restored=Metadata::decode(&bytes).unwrap();
  assert_eq!(restored.srv_layouts.ranges,value.srv_layouts.ranges);assert_eq!(restored.srv_layouts.mixed,value.srv_layouts.mixed);assert!(restored.srv_layouts.valid());
 }
 #[test]fn full_resource_declaration_capacity_preserves_uav_access_and_distinct_planes(){
  use crate::shader_native_contract::{SRV_LAYOUT_LIMIT,RESOURCE_LAYOUT_VERSION,SRV_LAYOUT_TEXEL,UAV_LAYOUT_TEXEL,RESOURCE_ACCESS_READ,RESOURCE_ACCESS_WRITE,RESOURCE_ACCESS_ATOMIC};
  let mut value=base();value.srv_layouts.version=RESOURCE_LAYOUT_VERSION;value.srv_layouts.count=SRV_LAYOUT_LIMIT as u32;
  for (i,r) in value.srv_layouts.ranges.iter_mut().enumerate(){
   *r=NativeSrvLayout{binding:if i<128{192+(i/128)as u8}else{65},first:if i<128{i as u8}else{(i-128)as u8},count:1,format:42,reserved:if i<128{SRV_LAYOUT_TEXEL}else{UAV_LAYOUT_TEXEL|RESOURCE_ACCESS_READ|RESOURCE_ACCESS_WRITE|if i==159{RESOURCE_ACCESS_ATOMIC}else{0}},..NativeSrvLayout::EMPTY};
  }
  let mut bytes=vec![0;value.byte_len().unwrap()];assert_eq!(value.encode(&mut bytes),Ok(bytes.len()));
  let restored=Metadata::decode(&bytes).unwrap();assert_eq!(restored.srv_layouts.ranges,value.srv_layouts.ranges);
  let mut layouts=super::super::SrvLayoutSet::EMPTY;layouts.append(&restored.srv_layouts,super::super::SRV_PIXEL_READ).unwrap();
  assert_eq!(layouts.get(192,127).unwrap().states,super::super::SRV_PIXEL_READ);
  assert_eq!(layouts.get(65,31).unwrap().states,8);assert_ne!(layouts.get(65,31).unwrap().flags&RESOURCE_ACCESS_ATOMIC,0);
  let mut old=bytes.clone();put(&mut old,4,(WORDS-32*6)as u32);let hash=checksum(&old);put(&mut old,7,hash);assert!(Metadata::decode(&old).is_err());
 }
 #[test]fn storage_image_shape_class_and_access_survive_cache_and_stage_union(){
  use crate::shader_native_contract::{RESOURCE_LAYOUT_VERSION,UAV_LAYOUT_IMAGE,RESOURCE_ACCESS_READ as READ,RESOURCE_ACCESS_WRITE as WRITE,RESOURCE_ACCESS_ATOMIC as ATOMIC};
  let mut value=base();value.srv_layouts.version=RESOURCE_LAYOUT_VERSION;value.srv_layouts.count=3;value.srv_layouts.mixed=1<<1;
  let declarations=[(1,1,2,0x311,41,READ|WRITE),(1,4,2,0x102,42,READ|WRITE|ATOMIC),(3,0,1,0x203,43,0)];
  for (r,(binding,first,count,shape,format,access)) in value.srv_layouts.ranges.iter_mut().zip(declarations){
   *r=NativeSrvLayout{binding,first,count,stride:shape,format,reserved:UAV_LAYOUT_IMAGE|access};
  }
  let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();let restored=Metadata::decode(&bytes).unwrap();
  assert_eq!(restored.srv_layouts.mixed,1<<1);
  let mut layouts=super::super::SrvLayoutSet::EMPTY;
  layouts.append(&restored.srv_layouts,super::super::SRV_PIXEL_READ).unwrap();layouts.append(&restored.srv_layouts,super::super::SRV_NON_PIXEL_READ).unwrap();
  for (binding,first,count,shape,format,access) in declarations{
   for element in first..first+count{let r=layouts.get(usize::from(binding),u32::from(element)).unwrap();assert_eq!((r.stride,r.image_shape,r.format,r.states,r.flags),(0,shape,u16::from(format),8,UAV_LAYOUT_IMAGE|access));}
  }
  for gap in [0,3,6]{assert!(layouts.get(1,gap).is_none());}
  let mut wrong=value.srv_layouts;wrong.ranges[0].reserved|=ATOMIC;assert!(!wrong.valid());
  wrong=value.srv_layouts;wrong.ranges[1].stride=0x302;assert!(!wrong.valid());
  wrong=value.srv_layouts;wrong.version=RESOURCE_LAYOUT_VERSION-1;assert!(!wrong.valid());
 }

 #[test]fn malformed_metadata_and_short_output_do_not_publish(){let value=base();let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();assert!(Metadata::decode(&bytes[..bytes.len()-4]).is_err());bytes[33]^=1;assert!(Metadata::decode(&bytes).is_err());bytes[33]^=1;put(&mut bytes,8+3+32+IO_WORDS+64,65536);let hash=checksum(&bytes);put(&mut bytes,7,hash);assert!(Metadata::decode(&bytes).is_err());let mut output=vec![0xa5;16];assert_eq!(value.encode(&mut output),Err(MORE_DATA));assert_eq!(output,vec![0xa5;16]);}
 #[test]fn mixed_builtin_input_roundtrip(){let mut value=base();value.stage=super::super::STAGE_PIXEL;value.io.version=crate::shader_native_contract::IO_VERSION;value.io.bytes=core::mem::size_of::<NativeIoRequirements>()as u32;crate::shader_native_contract::add_generic_io(&mut value.io.inputs[1],1,1,1);crate::shader_native_contract::add_native_io(&mut value.io.inputs[1],7,2,1,2);crate::shader_native_contract::add_generic_io(&mut value.io.inputs[1],4,2,4);let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();assert!(Metadata::decode(&bytes).unwrap().io==value.io);}
 #[test]fn packed_generic_io_roundtrip(){let mut value=base();value.stage=super::super::STAGE_VERTEX;value.io.version=crate::shader_native_contract::IO_VERSION;value.io.bytes=core::mem::size_of::<NativeIoRequirements>() as u32;for(mask,kind)in[(1,3),(2,1),(4,2),(8,3)]{crate::shader_native_contract::add_generic_io(&mut value.io.outputs[1],mask,kind,mask);}let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();assert!(Metadata::decode(&bytes).unwrap().io==value.io);}
 #[test]fn tessellation_signature_and_physical_root_roundtrip(){let mut value=base();value.stage=super::super::STAGE_HULL;value.io.version=crate::shader_native_contract::IO_VERSION;value.io.bytes=core::mem::size_of::<NativeIoRequirements>() as u32;value.io.tessellation=[3,3,2,1,1];value.io.patch_count=3;value.io.patches[0]=NativeSignature{system_value:11,register:3,mask:7,component_type:3,minimum_precision:0};value.io.patches[1]=NativeSignature{system_value:0,register:4,mask:3,component_type:1,minimum_precision:0};value.io.patches[2]=NativeSignature{system_value:0,register:5,mask:3,component_type:2,minimum_precision:0};value.plan.count=1;value.plan.root_count=1;value.plan.words=4;value.plan.parameters[0]=super::super::RootParameter{kind:1,words:4,visibility:3,..super::super::RootParameter::default()};let mut bytes=vec![0;value.byte_len().unwrap()];value.encode(&mut bytes).unwrap();let restored=Metadata::decode(&bytes).unwrap();assert!(restored.plan==value.plan);assert!(restored.io==value.io);}
 #[test]fn full_packed_patch_signature_roundtrip(){
  let mut value=base();value.stage=super::super::STAGE_HULL;value.io.version=crate::shader_native_contract::IO_VERSION;value.io.bytes=core::mem::size_of::<NativeIoRequirements>() as u32;value.io.tessellation=[3,3,2,1,1];value.io.patch_count=crate::shader_native_contract::SIGNATURE_LIMIT;
  for(i,p)in value.io.patches.iter_mut().enumerate(){*p=NativeSignature{register:(i/4)as u32,mask:1u32<<(i%4),component_type:3,..NativeSignature::default()};}
  let mut bytes=vec![0;value.byte_len().unwrap()];assert_eq!(value.encode(&mut bytes),Ok(bytes.len()));let restored=Metadata::decode(&bytes).unwrap();assert!(restored.io==value.io);
 }

}
