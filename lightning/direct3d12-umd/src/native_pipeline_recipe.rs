//! Pointer-free normalized compute/graphics PSO creation state. Shader/root
//! components and backend cache ownership are assembled by the full PSO layer.
use super::{GraphicsRequest,State};
use crate::{native_fixed_states as fixed,native_objects as objects};
use fixed::{GraphicsStateInputs,InputLayoutPlan,VertexElement};
const INVALID:i32=0x8007_0057u32 as i32;
const MORE_DATA:i32=0x887a_0003u32 as i32;
const MAGIC:u32=0x3152_5051;
const WORDS:usize=8+30+32*6;
pub const BYTES:usize=WORDS*4;
#[derive(Clone,Copy,PartialEq)]
pub struct Recipe {
 pub kind:u32,pub stages:u32,pub node:u32,pub mask:u32,pub topology:u32,
 pub targets:u32,pub formats:[u32;8],pub depth:u32,pub samples:u32,pub quality:u32,
 pub independent:u32,pub coverage:u32,pub raster:u32,pub depth_state:u64,
 pub blends:[u32;8],pub input:InputLayoutPlan,pub bias:fixed::RasterBias,
}
impl Recipe {
 pub const EMPTY:Self=Self{kind:0,stages:0,node:0,mask:0,topology:0,targets:0,formats:[0;8],depth:0,samples:0,quality:0,independent:0,coverage:0,raster:0,depth_state:0,bias:fixed::RasterBias::ZERO,blends:[0;8],input:InputLayoutPlan{count:0,elements:[VertexElement{slot:0,offset:0,format:0,class:0,step:0,register:0};32]}};
 pub fn compute(node:u32)->Self{Self{stages:32,node,..Self::EMPTY}}
 pub fn graphics(request:&GraphicsRequest,states:&GraphicsStateInputs,stages:u32)->Self{Self{kind:1,stages,node:request.node_mask,mask:request.sample_mask,topology:request.topology,targets:request.render_target_count,formats:request.formats(),depth:request.depth_format,samples:request.sample_count,quality:request.sample_quality,independent:states.independent_blend(),coverage:u32::from(states.alpha_to_coverage()),raster:states.plan().raster_flags,bias:fixed::RasterBias{constant:states.plan().depth_bias,clamp:states.plan().depth_bias_clamp,slope:states.plan().slope_scaled_depth_bias},depth_state:states.plan().depth_stencil_flags,blends:states.packed_blend_targets(),input:states.input_layout()}}
 pub fn valid(&self)->bool{
  if self.node>1{return false;}
  if self.kind==0{return *self==Self::compute(self.node);}
  self.bias.valid() && self.kind==1 && self.stages&!31==0 && self.stages&1!=0 && (self.stages&6==0 || self.stages&6==6) && (self.stages&6!=0)==(self.topology==4) && matches!(self.topology,1..=4) && self.targets<=8 && self.formats[..self.targets.min(8) as usize].iter().all(|f|crate::native_images::render_target_color_format(*f)) && (self.depth==0 || crate::native_images::supported_depth_format(self.depth)) && crate::native_images::supported_sample_count(self.samples) && crate::native_images::supported_sample_quality(self.samples,self.quality) && self.independent<=1 && self.coverage<=1 && (self.independent!=0 || self.blends.iter().all(|v|*v==self.blends[0])) && self.blends.iter().all(|v|fixed::blend_plan(u64::from(*v)).is_some()) && fixed::supported(objects::KIND_RASTERIZER_STATE,u64::from(self.raster)) && fixed::supported_depth_state(self.depth_state) && (fixed::forced_sample_count(self.raster)==0 || (self.samples==1 && self.depth==0 && self.depth_state==0)) && (self.depth_state&u64::from(fixed::DEPTH_ENABLE)==0 || self.depth!=0) && (self.depth_state&u64::from(fixed::STENCIL_ENABLE)==0 || crate::native_images::supported_stencil_format(self.depth)) && fixed::input_plan_valid(&self.input)
 }
 pub fn encode(&self,out:&mut[u8])->Result<usize,i32>{
  if out.len()<BYTES{return Err(MORE_DATA);}if !self.valid(){return Err(INVALID);}let out=&mut out[..BYTES];
  let mut w=Writer{bytes:out,at:0};for value in [MAGIC,3,BYTES as u32,self.kind,self.stages,self.node,self.quality,0,self.mask,self.topology,self.targets]{w.put(value);}for value in self.formats{w.put(value);}for value in [self.depth,self.samples,self.independent,self.coverage,self.raster,self.depth_state as u32,(self.depth_state>>32) as u32]{w.put(value);}for value in self.blends{w.put(value);}for value in [self.bias.constant as u32,self.bias.clamp.to_bits(),self.bias.slope.to_bits()]{w.put(value);}w.put(self.input.count);
  for e in &self.input.elements{for v in [e.slot,e.offset,e.format,e.class,e.step,e.register]{w.put(v);}}
  debug_assert_eq!(w.at,WORDS);let hash=checksum(out);out[28..32].copy_from_slice(&hash.to_le_bytes());Ok(BYTES)
 }
 pub fn decode(bytes:&[u8])->Result<Self,i32>{
  if bytes.len()!=BYTES{return Err(INVALID);}let mut r=Reader{bytes,at:0};
  if r.get()!=MAGIC || r.get()!=3 || r.get()!=BYTES as u32{return Err(INVALID);}let mut out=Self{kind:r.get(),stages:r.get(),node:r.get(),..Self::EMPTY};out.quality=r.get();if r.get()!=checksum(bytes){return Err(INVALID);}
  out.mask=r.get();out.topology=r.get();out.targets=r.get();for value in &mut out.formats{*value=r.get();}out.depth=r.get();out.samples=r.get();out.independent=r.get();out.coverage=r.get();out.raster=r.get();out.depth_state=u64::from(r.get())|(u64::from(r.get())<<32);for value in &mut out.blends{*value=r.get();}out.bias=fixed::RasterBias{constant:r.get() as i32,clamp:f32::from_bits(r.get()),slope:f32::from_bits(r.get())};out.input.count=r.get();
  for e in &mut out.input.elements{*e=VertexElement{slot:r.get(),offset:r.get(),format:r.get(),class:r.get(),step:r.get(),register:r.get()};}debug_assert_eq!(r.at,WORDS);if out.valid(){Ok(out)}else{Err(INVALID)}
 }
}
struct Writer<'a>{bytes:&'a mut[u8],at:usize}impl Writer<'_>{fn put(&mut self,v:u32){self.bytes[self.at*4..self.at*4+4].copy_from_slice(&v.to_le_bytes());self.at+=1;}}
struct Reader<'a>{bytes:&'a[u8],at:usize}impl Reader<'_>{fn get(&mut self)->u32{let v=u32::from_le_bytes(self.bytes[self.at*4..self.at*4+4].try_into().unwrap());self.at+=1;v}}
fn checksum(bytes:&[u8])->u32{let mut hash=0x811c9dc5u32;for (i,&v) in bytes.iter().enumerate(){if !(28..32).contains(&i){hash=(hash^u32::from(v)).wrapping_mul(0x01000193);}}hash}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pipeline_recipe_write(device:usize,dc:u64,storage:usize,cookie:u64,out:*mut u8,bytes:*mut usize)->i32{
 if bytes.is_null(){return INVALID;}
 let recipe=super::with_registry(|r|r.iter().find(|p|p.state==State::Live && p.device==device && p.device_cookie==dc && p.storage==storage && p.cookie==cookie).map(|p|p.recipe));let Some(recipe)=recipe else{return INVALID;};
 if out.is_null(){unsafe{bytes.write(BYTES)};return 0;}if unsafe{bytes.read()}<BYTES{unsafe{bytes.write(BYTES)};return MORE_DATA;}match recipe.encode(unsafe{core::slice::from_raw_parts_mut(out,BYTES)}){Ok(n)=>{unsafe{bytes.write(n)};0},Err(status)=>status}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pipeline_recipe_restore(device:usize,dc:u64,root:usize,rc:u64,storage:usize,data:*const u8,bytes:usize,shader_keys:*const usize,shader_cookies:*const u64,output:*mut u64)->i32{
 unsafe{restore(device,dc,root,rc,storage,data,bytes,shader_keys,shader_cookies,output,None)}
}
pub(super) unsafe fn restore(device:usize,dc:u64,root:usize,rc:u64,storage:usize,data:*const u8,bytes:usize,shader_keys:*const usize,shader_cookies:*const u64,output:*mut u64,cache:Option<&[u8]>)->i32{
 if data.is_null() || bytes!=BYTES || shader_keys.is_null() || shader_cookies.is_null() || output.is_null(){return INVALID;}
 let recipe=match Recipe::decode(unsafe{core::slice::from_raw_parts(data,bytes)}){Ok(recipe)=>recipe,Err(status)=>return status};let keys=unsafe{shader_keys.cast::<[usize;6]>().read_unaligned()};let cookies=unsafe{shader_cookies.cast::<[u64;6]>().read_unaligned()};
 if (0..6).any(|i|if recipe.stages&(1<<i)!=0{keys[i]==0 || cookies[i]==0}else{keys[i]!=0 || cookies[i]!=0}){return INVALID;}
 if recipe.kind==0{return unsafe{super::create_compute_impl(device,dc,root,rc,keys[5],cookies[5],storage,recipe.node,0,output,cache)};}
 // Construction-only fixed-state keys are disjoint,aligned owned stack storage.
 // A baked PSO retains no fixed-state key;all temporary claims retire on exit.
 let mut state_storage=[0u64;4];let mut state_cookies=[0u64;4];let kinds=[objects::KIND_BLEND_STATE,objects::KIND_RASTERIZER_STATE,objects::KIND_DEPTH_STENCIL_STATE,objects::KIND_ELEMENT_LAYOUT];let mut created=0;let mut status=0;
 for i in 0..4{let key=state_storage.as_mut_ptr().wrapping_add(i) as usize;
  status=match i{0=>unsafe{fixed::ql_dx12_native_coverage_blend_create(device,dc,key,recipe.independent,recipe.coverage,recipe.blends.as_ptr(),&mut state_cookies[i])},1=>unsafe{fixed::ql_dx12_native_rasterizer_create(device,dc,key,recipe.raster,recipe.bias.constant,recipe.bias.clamp,recipe.bias.slope,&mut state_cookies[i])},2=>unsafe{fixed::ql_dx12_native_fixed_state_create(device,dc,key,kinds[i],recipe.depth_state,&mut state_cookies[i])},_=>unsafe{fixed::ql_dx12_native_element_layout_create(device,dc,key,recipe.input.count,recipe.input.elements.as_ptr(),&mut state_cookies[i])}};
  if status<0{break;}created+=1;
 }
 if status>=0{
  let mut request=GraphicsRequest{root,root_cookie:rc,vertex:keys[0],vertex_cookie:cookies[0],hull:keys[1],hull_cookie:cookies[1],domain:keys[2],domain_cookie:cookies[2],geometry:keys[3],geometry_cookie:cookies[3],pixel:keys[4],pixel_cookie:cookies[4],blend:state_storage.as_ptr() as usize,blend_cookie:state_cookies[0],rasterizer:unsafe{state_storage.as_ptr().add(1)} as usize,rasterizer_cookie:state_cookies[1],depth_stencil:unsafe{state_storage.as_ptr().add(2)} as usize,depth_stencil_cookie:state_cookies[2],input_layout:unsafe{state_storage.as_ptr().add(3)} as usize,input_layout_cookie:state_cookies[3],node_mask:recipe.node,sample_mask:recipe.mask,topology:recipe.topology,render_target_count:recipe.targets,render_target_format:recipe.formats[0],depth_format:recipe.depth,sample_count:recipe.samples,sample_quality:recipe.quality,..GraphicsRequest::default()};request.render_target_format_tail.copy_from_slice(&recipe.formats[1..]);status=unsafe{super::create_graphics_impl(device,dc,storage,&request,output,cache)};
 }
 for i in (0..created).rev(){let result=fixed::ql_dx12_native_fixed_state_retire(device,dc,state_storage.as_ptr().wrapping_add(i) as usize,state_cookies[i],kinds[i]);assert!(result>=0,"completed native PSO creation releases every temporary fixed state");}status
}

#[cfg(test)]mod tests{
 use super::*;
 fn graphics()->Recipe{Recipe{kind:1,stages:17,mask:0x55aa55aa,topology:3,targets:2,formats:[28,10,0,0,0,0,0,0],depth:45,samples:4,independent:1,coverage:1,raster:fixed::RASTER_SUPPORTED_FLAGS|fixed::RASTER_CULL_BACK,depth_state:u64::from(fixed::DEPTH_ENABLE|fixed::DEPTH_WRITE|(4<<fixed::DEPTH_COMPARE_SHIFT)),blends:[15,3,0,0,0,0,0,0],..Recipe::EMPTY}}
 #[test]fn recipe_preserves_mrt_depth_sampling_and_input_divisors(){let mut recipe=graphics();recipe.input.count=1;recipe.input.elements[0]=VertexElement{slot:31,offset:16,format:2,class:1,step:7,register:4};let mut bytes=[0;BYTES];recipe.encode(&mut bytes).unwrap();let restored=Recipe::decode(&bytes).unwrap();assert!(restored==recipe);assert_eq!(restored.input.requirements().instance_slots,1<<31);}
 #[test]fn recipe_keeps_compute_tessellation_and_discard_stage_shapes(){let mut bytes=[0;BYTES];for recipe in [Recipe::compute(1),Recipe{stages:31,topology:4,..graphics()},Recipe{stages:9,targets:0,formats:[0;8],depth:0,depth_state:0,..graphics()}]{recipe.encode(&mut bytes).unwrap();assert!(Recipe::decode(&bytes).unwrap()==recipe);}let invalid=Recipe{stages:19,..graphics()};assert!(!invalid.valid());}
 #[test]fn attachment_free_forced_sampling_roundtrips_and_preserves_restrictions(){
  let base=Recipe{targets:0,formats:[0;8],depth:0,depth_state:0,samples:1,quality:0,coverage:0,..graphics()};
  for count in [0,1,4,8,16]{let recipe=Recipe{raster:fixed::RASTER_SUPPORTED_FLAGS|(count<<fixed::RASTER_FORCED_SAMPLE_SHIFT),..base};let mut bytes=[0;BYTES];recipe.encode(&mut bytes).unwrap();assert!(Recipe::decode(&bytes).unwrap()==recipe);if count!=0{assert!(!Recipe{depth:45,..recipe}.valid());assert!(!Recipe{samples:4,..recipe}.valid());assert!(!Recipe{depth_state:fixed::DEPTH_ENABLE as u64,..recipe}.valid());}}
  for count in [2,3,5,31]{assert!(!Recipe{raster:fixed::RASTER_SUPPORTED_FLAGS|(count<<fixed::RASTER_FORCED_SAMPLE_SHIFT),..base}.valid());}
  assert!(Recipe{stages:1,..base}.valid());
 }
 #[test]fn recipe_preserves_standard_pattern_and_rejects_center_until_implemented(){let recipe=Recipe{quality:u32::MAX,..graphics()};let mut bytes=[0;BYTES];recipe.encode(&mut bytes).unwrap();assert!(Recipe::decode(&bytes).unwrap()==recipe);assert!(!Recipe{quality:u32::MAX-1,..recipe}.valid());assert!(!Recipe{samples:1,..recipe}.valid());}
 #[test]fn malformed_recipe_and_short_output_do_not_publish(){let recipe=graphics();let mut bytes=[0;BYTES];recipe.encode(&mut bytes).unwrap();assert!(Recipe::decode(&bytes[..BYTES-4]).is_err());bytes[35]^=1;assert!(Recipe::decode(&bytes).is_err());bytes[35]^=1;bytes[(8+3+8+1+1)*4..(8+3+8+1+1)*4+4].copy_from_slice(&2u32.to_le_bytes());let hash=checksum(&bytes);bytes[28..32].copy_from_slice(&hash.to_le_bytes());assert!(Recipe::decode(&bytes).is_err());let mut short=[0xa5;16];assert_eq!(recipe.encode(&mut short),Err(MORE_DATA));assert_eq!(short,[0xa5;16]);}
}

#[cfg(test)]mod bias_tests{
 use super::*;
 #[test]fn nonzero_bias_and_signed_zero_survive_recipe_bytes(){
  let recipe=Recipe{kind:1,stages:17,topology:3,targets:1,formats:[28,0,0,0,0,0,0,0],samples:1,raster:fixed::RASTER_SUPPORTED_FLAGS,blends:[15;8],bias:fixed::RasterBias{constant:i32::MIN,clamp:-0.0,slope:-2.5},..Recipe::EMPTY};
  let mut bytes=[0;BYTES];recipe.encode(&mut bytes).unwrap();let decoded=Recipe::decode(&bytes).unwrap();assert_eq!(decoded.bias.constant,i32::MIN);assert_eq!(decoded.bias.clamp.to_bits(),(-0.0f32).to_bits());assert_eq!(decoded.bias.slope,-2.5);let mut copy=[0;BYTES];decoded.encode(&mut copy).unwrap();assert_eq!(bytes,copy);
  assert!(!Recipe{bias:fixed::RasterBias{clamp:f32::NAN,..recipe.bias},..recipe}.valid());
 }
}
